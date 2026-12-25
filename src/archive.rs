use crate::ffi::{
    city64, deflate_decompress, deflate_decompress_exact, gdeflate_decompress, zlib_decompress,
    DecompressError,
};
use byteorder::{LittleEndian, ReadBytesExt};
// Deterministic hasher: std HashMap seeds randomly per process, which made
// iteration order - and therefore duplicate-token winner selection - vary
// between identical runs.
use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};
use std::cell::RefCell;
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;

const GDEFLATE_TILE_SIZE: usize = 64 * 1024;
const READ_START_BUFFER_SIZE: usize = 4 * 1024;

thread_local! {
    static GDEFLATE_TILE_BUF: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

#[cfg(unix)]
fn read_exact_at(file: &File, buf: &mut [u8], offset: u64) -> std::io::Result<()> {
    use std::os::unix::fs::FileExt;
    file.read_exact_at(buf, offset)
}

#[cfg(windows)]
fn read_exact_at(file: &File, mut buf: &mut [u8], mut offset: u64) -> std::io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        match file.seek_read(buf, offset) {
            Ok(0) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "failed to fill whole buffer",
                ));
            }
            Ok(n) => {
                buf = &mut buf[n..];
                offset += n as u64;
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn decompress_zlib(raw: &[u8], expected_size: usize) -> Result<Vec<u8>, String> {
    let mut out = vec![0u8; expected_size];
    match zlib_decompress(raw, &mut out) {
        Ok(actual) => {
            out.truncate(actual);
            Ok(out)
        }
        Err(DecompressError::InsufficientSpace) => {
            let mut decoder = flate2::read::ZlibDecoder::new(raw);
            let mut fallback = Vec::with_capacity(expected_size);
            decoder
                .read_to_end(&mut fallback)
                .map_err(|e| e.to_string())?;
            Ok(fallback)
        }
        Err(e) => Err(e.to_string()),
    }
}

fn decompress_deflate(raw: &[u8], expected_size: usize) -> Result<Vec<u8>, String> {
    let mut out = vec![0u8; expected_size];
    match deflate_decompress(raw, &mut out) {
        Ok(actual) => {
            out.truncate(actual);
            Ok(out)
        }
        Err(DecompressError::InsufficientSpace) => {
            let mut decoder = flate2::read::DeflateDecoder::new(raw);
            let mut fallback = Vec::with_capacity(expected_size);
            decoder
                .read_to_end(&mut fallback)
                .map_err(|e| e.to_string())?;
            Ok(fallback)
        }
        Err(e) => Err(e.to_string()),
    }
}

struct FileRange<'a> {
    file: &'a File,
    offset: u64,
    remaining: usize,
}

impl Read for FileRange<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let length = buf.len().min(self.remaining);
        read_exact_at(self.file, &mut buf[..length], self.offset)?;
        self.offset += length as u64;
        self.remaining -= length;
        Ok(length)
    }
}

pub trait FileEntry: Send + Sync {
    fn read(&self) -> Result<Vec<u8>, String>;

    /// The first `length` bytes, or the whole file when it is shorter.
    fn read_start(&self, length: usize) -> Result<Vec<u8>, String> {
        let mut data = self.read()?;
        data.truncate(length);
        Ok(data)
    }
}

#[derive(Clone, Debug)]
pub struct DirectoryEntry {
    pub hash: u64,
    pub files: Vec<String>,
    pub subdirectories: Vec<String>,
}

#[derive(Clone)]
pub struct CombinedEntries {
    pub archives: Vec<Arc<Entries>>,
}

impl CombinedEntries {
    pub fn new(archives: Vec<Arc<Entries>>) -> Self {
        Self { archives }
    }

    pub fn get_file(&self, path: &str) -> Option<Arc<dyn FileEntry>> {
        for arch in self.archives.iter().rev() {
            if let Some(f) = arch.get_file(path) {
                return Some(f);
            }
        }
        None
    }

    pub fn get_all_files(&self, path: &str) -> Vec<Arc<dyn FileEntry>> {
        let mut res = Vec::new();
        for arch in &self.archives {
            if let Some(f) = arch.get_file(path) {
                res.push(f);
            }
        }
        res
    }

    pub fn get_directory(&self, path: &str) -> Option<DirectoryEntry> {
        let mut files_set: HashSet<String> = HashSet::default();
        let mut subdirs_set: HashSet<String> = HashSet::default();
        let mut found = false;
        let mut hash = 0;

        for arch in &self.archives {
            if let Some(dir) = arch.get_directory(path) {
                found = true;
                hash = dir.hash;
                for f in &dir.files {
                    files_set.insert(f.clone());
                }
                for s in &dir.subdirectories {
                    subdirs_set.insert(s.clone());
                }
            }
        }

        if found {
            Some(DirectoryEntry {
                hash,
                files: files_set.into_iter().collect(),
                subdirectories: subdirs_set.into_iter().collect(),
            })
        } else {
            None
        }
    }
}

pub struct Entries {
    pub salt: u16,
    pub directories: HashMap<u64, DirectoryEntry>,
    pub files: HashMap<u64, Arc<dyn FileEntry>>,
}

impl Entries {
    pub fn new(salt: u16) -> Self {
        Self {
            salt,
            directories: HashMap::default(),
            files: HashMap::default(),
        }
    }

    pub fn get_directory(&self, path: &str) -> Option<&DirectoryEntry> {
        let hash = city64(path, self.salt);
        self.directories.get(&hash)
    }

    pub fn get_file(&self, path: &str) -> Option<Arc<dyn FileEntry>> {
        let hash = city64(path, self.salt);
        self.files.get(&hash).cloned()
    }
}

pub fn open_archive(path: &Path) -> Result<Entries, String> {
    let mut file = File::open(path).map_err(|e| e.to_string())?;
    let mut magic = [0u8; 4];
    if file.read_exact(&mut magic).is_ok() && &magic == b"SCS#" {
        let version = file.read_u16::<LittleEndian>().map_err(|e| e.to_string())?;
        file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
        if version == 1 {
            return parse_scs_v1(file, path);
        } else if version == 2 {
            return parse_scs_v2(file, path);
        }
    }
    file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    parse_zip(file, path)
}

// --- HashFS V2 ---

#[derive(Debug)]
struct EntryV2Metadata {
    offset: u64,
    compressed_size: u32,
    uncompressed_size: u32,
    compression: u8,
}

#[derive(Debug, Clone)]
struct ImageMeta {
    width: u32,
    height: u32,
    mipmap_count: u32,
    format: u32,
    is_cube: bool,
}

struct ScsV2FileEntry {
    file: Arc<File>,
    metadata: EntryV2Metadata,
    image_meta: Option<ImageMeta>,
}

impl FileEntry for ScsV2FileEntry {
    fn read_start(&self, length: usize) -> Result<Vec<u8>, String> {
        let stored = FileRange {
            file: &self.file,
            offset: self.metadata.offset,
            remaining: self.metadata.compressed_size as usize,
        };
        let mut start = Vec::with_capacity(length);
        match (self.metadata.compression, &self.image_meta) {
            (0, None) => stored.take(length as u64).read_to_end(&mut start),
            (1, None) => {
                let compressed = BufReader::with_capacity(READ_START_BUFFER_SIZE, stored);
                flate2::bufread::ZlibDecoder::new(compressed)
                    .take(length as u64)
                    .read_to_end(&mut start)
            }
            _ => {
                let mut data = self.read()?;
                data.truncate(length);
                return Ok(data);
            }
        }
        .map_err(|e| e.to_string())?;
        Ok(start)
    }

    fn read(&self) -> Result<Vec<u8>, String> {
        let mut raw = vec![0u8; self.metadata.compressed_size as usize];
        read_exact_at(&self.file, &mut raw, self.metadata.offset).map_err(|e| e.to_string())?;

        let decompressed = match self.metadata.compression {
            0 => raw,
            1 => decompress_zlib(&raw, self.metadata.uncompressed_size as usize)?,
            2 => decompress_deflate(&raw, self.metadata.uncompressed_size as usize)?,
            3 => {
                if raw.len() < 12 {
                    return Err("GDeflate data too small".to_string());
                }
                let num_tiles = u16::from_le_bytes([raw[2], raw[3]]) as usize;
                if num_tiles == 0 {
                    return Err("Invalid GDeflate tile count".to_string());
                }
                let tile_offsets_bytes = (num_tiles - 1) * 4;
                let tile_offsets_start = 12;
                let tile_offsets_end = tile_offsets_start + tile_offsets_bytes;
                if raw.len() < tile_offsets_end {
                    return Err("Invalid GDeflate tile offsets".to_string());
                }

                let tiles_data = &raw[tile_offsets_end..];
                let uncompressed_size = self.metadata.uncompressed_size as usize;
                let mut output_buffer = vec![0u8; uncompressed_size];

                for tile_index in 0..num_tiles {
                    let tile_start = if tile_index == 0 {
                        0
                    } else {
                        let idx = tile_offsets_start + (tile_index - 1) * 4;
                        u32::from_le_bytes([raw[idx], raw[idx + 1], raw[idx + 2], raw[idx + 3]])
                            as usize
                    };
                    if tile_start > tiles_data.len() {
                        return Err("Invalid GDeflate tile offset".to_string());
                    }
                    let tile_data = &tiles_data[tile_start..];
                    let output_offset = tile_index * GDEFLATE_TILE_SIZE;
                    if output_offset >= uncompressed_size {
                        break;
                    }
                    let remaining = uncompressed_size - output_offset;
                    if remaining >= GDEFLATE_TILE_SIZE {
                        gdeflate_decompress(
                            tile_data,
                            &mut output_buffer[output_offset..output_offset + GDEFLATE_TILE_SIZE],
                        )?;
                    } else {
                        GDEFLATE_TILE_BUF.with(|cell| -> Result<(), String> {
                            let mut tile_buf = cell.borrow_mut();
                            if tile_buf.len() < GDEFLATE_TILE_SIZE {
                                tile_buf.resize(GDEFLATE_TILE_SIZE, 0);
                            }
                            let actual = gdeflate_decompress(
                                tile_data,
                                &mut tile_buf[..GDEFLATE_TILE_SIZE],
                            )?;
                            let to_copy = actual.min(remaining);
                            output_buffer[output_offset..output_offset + to_copy]
                                .copy_from_slice(&tile_buf[..to_copy]);
                            Ok(())
                        })?;
                    }
                }
                output_buffer
            }
            c => return Err(format!("unsupported compression type {}", c)),
        };

        if let Some(ref img_meta) = self.image_meta {
            // Build DDS header for TOBJ file
            let mut dds_file = Vec::with_capacity(148 + decompressed.len());
            dds_file.extend_from_slice(b"DDS ");

            // DdsHeader (124 bytes)
            let mut dds_header = [0u8; 124];
            dds_header[0..4].copy_from_slice(&124u32.to_le_bytes()); // size
            dds_header[8..12].copy_from_slice(&img_meta.height.to_le_bytes());
            dds_header[12..16].copy_from_slice(&img_meta.width.to_le_bytes());
            dds_header[16..20].copy_from_slice(&(decompressed.len() as u32).to_le_bytes());
            dds_header[24..28].copy_from_slice(&img_meta.mipmap_count.to_le_bytes());

            // PixelFormat
            dds_header[72..76].copy_from_slice(&32u32.to_le_bytes());
            dds_header[76..80].copy_from_slice(&0x4u32.to_le_bytes()); // DDPF_FOURCC
            dds_header[80..84].copy_from_slice(b"DX10");

            dds_file.extend_from_slice(&dds_header);

            // DdsHeaderDX10 (20 bytes)
            let mut dx10_header = [0u8; 20];
            dx10_header[0..4].copy_from_slice(&img_meta.format.to_le_bytes());
            dx10_header[4..8].copy_from_slice(&3u32.to_le_bytes()); // Texture2D
            if img_meta.is_cube {
                dx10_header[8..12].copy_from_slice(&0x4u32.to_le_bytes());
            }
            dx10_header[12..16].copy_from_slice(&1u32.to_le_bytes());

            dds_file.extend_from_slice(&dx10_header);
            dds_file.extend_from_slice(&decompressed);

            Ok(dds_file)
        } else {
            Ok(decompressed)
        }
    }
}

fn parse_scs_v2(mut file: File, _path: &Path) -> Result<Entries, String> {
    file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;

    let mut header_buf = [0u8; 56];
    file.read_exact(&mut header_buf)
        .map_err(|e| e.to_string())?;

    let magic = &header_buf[0..4];
    let version = u16::from_le_bytes([header_buf[4], header_buf[5]]);
    let salt = u16::from_le_bytes([header_buf[6], header_buf[7]]);
    let hash_method = &header_buf[8..12];

    if magic != b"SCS#" || hash_method != b"CITY" || version != 2 {
        return Err("Invalid SCS V2 header".to_string());
    }

    let entry_table_count = u32::from_le_bytes([
        header_buf[12],
        header_buf[13],
        header_buf[14],
        header_buf[15],
    ]) as usize;
    let entry_table_compressed_size = u32::from_le_bytes([
        header_buf[16],
        header_buf[17],
        header_buf[18],
        header_buf[19],
    ]) as usize;
    let metadata_table_size = u32::from_le_bytes([
        header_buf[20],
        header_buf[21],
        header_buf[22],
        header_buf[23],
    ]) as usize;
    let metadata_table_compressed_size = u32::from_le_bytes([
        header_buf[24],
        header_buf[25],
        header_buf[26],
        header_buf[27],
    ]) as usize;

    let entry_table_offset = u64::from_le_bytes(header_buf[28..36].try_into().unwrap());
    let metadata_table_offset = u64::from_le_bytes(header_buf[36..44].try_into().unwrap());

    // Read Entry Table
    file.seek(SeekFrom::Start(entry_table_offset))
        .map_err(|e| e.to_string())?;
    let mut entry_table_raw = vec![0u8; entry_table_compressed_size];
    file.read_exact(&mut entry_table_raw)
        .map_err(|e| e.to_string())?;

    // `.tlmp` archives (TrucklineMP) can store tables uncompressed while the
    // header's size fields still differ, so only inflate when the zlib magic
    // is actually present.
    let is_zlib =
        |data: &[u8]| data.len() >= 2 && data[0] == 0x78 && matches!(data[1], 0x01 | 0x9c | 0xda);
    let entry_table_bytes =
        if entry_table_compressed_size != entry_table_count * 16 && is_zlib(&entry_table_raw) {
            decompress_zlib(&entry_table_raw, entry_table_count * 16)?
        } else {
            entry_table_raw
        };

    // Read Metadata Table
    file.seek(SeekFrom::Start(metadata_table_offset))
        .map_err(|e| e.to_string())?;
    let mut metadata_table_raw = vec![0u8; metadata_table_compressed_size];
    file.read_exact(&mut metadata_table_raw)
        .map_err(|e| e.to_string())?;

    let metadata_table_bytes =
        if metadata_table_compressed_size != metadata_table_size && is_zlib(&metadata_table_raw) {
            decompress_zlib(&metadata_table_raw, metadata_table_size)?
        } else {
            metadata_table_raw
        };

    let file_arc = Arc::new(file);
    let mut entries = Entries::new(salt);

    for i in 0..entry_table_count {
        let off = i * 16;
        let hash = u64::from_le_bytes(entry_table_bytes[off..off + 8].try_into().unwrap());
        let metadata_index =
            u32::from_le_bytes(entry_table_bytes[off + 8..off + 12].try_into().unwrap()) as usize;
        let metadata_count =
            u16::from_le_bytes([entry_table_bytes[off + 12], entry_table_bytes[off + 13]]) as usize;
        let flags = entry_table_bytes[off + 14];
        let is_directory = (flags & 0x01) != 0;

        let mut assoc_plain_offset = 0u64;
        let mut assoc_compressed_size = 0u32;
        let mut assoc_uncompressed_size = 0u32;
        let mut assoc_compression = 0u8;
        let mut image_meta: Option<ImageMeta> = None;

        for j in 0..metadata_count {
            let meta_hdr_off = 4 * (metadata_index + j);
            if meta_hdr_off + 4 > metadata_table_bytes.len() {
                continue;
            }
            let index = (u32::from_le_bytes([
                metadata_table_bytes[meta_hdr_off],
                metadata_table_bytes[meta_hdr_off + 1],
                metadata_table_bytes[meta_hdr_off + 2],
                0,
            ])) as usize;
            let meta_type = metadata_table_bytes[meta_hdr_off + 3];

            let entry_off = 4 * index;
            if meta_type == 1 && entry_off + 8 <= metadata_table_bytes.len() {
                // ImageMeta
                let width = u16::from_le_bytes([
                    metadata_table_bytes[entry_off],
                    metadata_table_bytes[entry_off + 1],
                ]) as u32
                    + 1;
                let height = u16::from_le_bytes([
                    metadata_table_bytes[entry_off + 2],
                    metadata_table_bytes[entry_off + 3],
                ]) as u32
                    + 1;
                let img_val = u32::from_le_bytes([
                    metadata_table_bytes[entry_off + 4],
                    metadata_table_bytes[entry_off + 5],
                    metadata_table_bytes[entry_off + 6],
                    metadata_table_bytes[entry_off + 7],
                ]);
                let mipmap_count = 1 + (img_val & 0xf);
                let format = (img_val >> 4) & 0xff;
                let is_cube = ((img_val >> 12) & 0b11) != 0;
                image_meta = Some(ImageMeta {
                    width,
                    height,
                    mipmap_count,
                    format,
                    is_cube,
                });
            } else if (meta_type == 129 || meta_type == 128 || meta_type == 132)
                && entry_off + 16 <= metadata_table_bytes.len()
            {
                // Plain / Directory / MipTail Meta
                let packed_comp = u32::from_le_bytes([
                    metadata_table_bytes[entry_off],
                    metadata_table_bytes[entry_off + 1],
                    metadata_table_bytes[entry_off + 2],
                    metadata_table_bytes[entry_off + 3],
                ]);
                assoc_compressed_size = packed_comp & 0x0f_ff_ff_ff;
                assoc_compression = ((packed_comp & 0xf0_00_00_00) >> 28) as u8;
                assoc_uncompressed_size = u32::from_le_bytes([
                    metadata_table_bytes[entry_off + 4],
                    metadata_table_bytes[entry_off + 5],
                    metadata_table_bytes[entry_off + 6],
                    metadata_table_bytes[entry_off + 7],
                ]) & 0x0f_ff_ff_ff;
                let raw_offset = u32::from_le_bytes([
                    metadata_table_bytes[entry_off + 12],
                    metadata_table_bytes[entry_off + 13],
                    metadata_table_bytes[entry_off + 14],
                    metadata_table_bytes[entry_off + 15],
                ]);
                assoc_plain_offset = (raw_offset as u64) * 16;
            }
        }

        let metadata = EntryV2Metadata {
            offset: assoc_plain_offset,
            compressed_size: assoc_compressed_size,
            uncompressed_size: assoc_uncompressed_size,
            compression: assoc_compression,
        };

        if is_directory {
            // Read directory content to get subdirectories and files
            let dir_entry = ScsV2FileEntry {
                file: file_arc.clone(),
                metadata,
                image_meta: None,
            };
            let mut subdirectories = Vec::new();
            let mut files = Vec::new();

            if let Ok(data) = dir_entry.read() {
                if data.len() >= 4 {
                    let num_strings =
                        u32::from_le_bytes([data[0], data[1], data[2], data[3]]) as usize;
                    if data.len() >= 4 + num_strings {
                        let string_lengths = &data[4..4 + num_strings];
                        let mut curr = 4 + num_strings;
                        for &len in string_lengths {
                            let len = len as usize;
                            if curr + len <= data.len() {
                                if let Ok(s) = std::str::from_utf8(&data[curr..curr + len]) {
                                    if let Some(name) = s.strip_prefix('/') {
                                        subdirectories.push(name.to_string());
                                    } else {
                                        files.push(s.to_string());
                                    }
                                }
                                curr += len;
                            }
                        }
                    }
                }
            }

            entries.directories.insert(
                hash,
                DirectoryEntry {
                    hash,
                    subdirectories,
                    files,
                },
            );
        } else {
            entries.files.insert(
                hash,
                Arc::new(ScsV2FileEntry {
                    file: file_arc.clone(),
                    metadata,
                    image_meta,
                }),
            );
        }
    }

    Ok(entries)
}

// --- HashFS V1 ---

fn parse_scs_v1(mut file: File, _path: &Path) -> Result<Entries, String> {
    let mut header_buf = [0u8; 20];
    file.read_exact(&mut header_buf)
        .map_err(|e| e.to_string())?;

    let salt = u16::from_le_bytes([header_buf[6], header_buf[7]]);
    let num_entries = u32::from_le_bytes([
        header_buf[12],
        header_buf[13],
        header_buf[14],
        header_buf[15],
    ]) as usize;
    let entries_offset = u32::from_le_bytes([
        header_buf[16],
        header_buf[17],
        header_buf[18],
        header_buf[19],
    ]) as u64;

    file.seek(SeekFrom::Start(entries_offset))
        .map_err(|e| e.to_string())?;

    let table_size = num_entries * 32;
    let mut table_buf = vec![0u8; table_size];
    file.read_exact(&mut table_buf).map_err(|e| e.to_string())?;

    let file_arc = Arc::new(file);
    let mut entries = Entries::new(salt);

    for i in 0..num_entries {
        let entry_buf = &table_buf[i * 32..(i + 1) * 32];

        let hash = u64::from_le_bytes(entry_buf[0..8].try_into().unwrap());
        let offset = u64::from_le_bytes(entry_buf[8..16].try_into().unwrap());
        let flags = u32::from_le_bytes(entry_buf[16..20].try_into().unwrap());
        let _crc = u32::from_le_bytes(entry_buf[20..24].try_into().unwrap());
        let uncompressed_size = u32::from_le_bytes(entry_buf[24..28].try_into().unwrap());
        let compressed_size = u32::from_le_bytes(entry_buf[28..32].try_into().unwrap());

        let is_directory = (flags & 0x01) != 0;
        let is_compressed = (flags & 0x02) != 0;

        let metadata = EntryV2Metadata {
            offset,
            compressed_size,
            uncompressed_size,
            compression: if is_compressed { 1 } else { 0 },
        };

        if is_directory {
            let dir_file = ScsV2FileEntry {
                file: file_arc.clone(),
                metadata,
                image_meta: None,
            };
            let mut subdirectories = Vec::new();
            let mut files = Vec::new();
            if let Ok(data) = dir_file.read() {
                if let Ok(text) = std::str::from_utf8(&data) {
                    for line in text.lines() {
                        let line = line.trim();
                        if line.is_empty() {
                            continue;
                        }
                        if let Some(name) = line.strip_prefix('*') {
                            subdirectories.push(name.to_string());
                        } else {
                            files.push(line.to_string());
                        }
                    }
                }
            }
            entries.directories.insert(
                hash,
                DirectoryEntry {
                    hash,
                    subdirectories,
                    files,
                },
            );
        } else {
            entries.files.insert(
                hash,
                Arc::new(ScsV2FileEntry {
                    file: file_arc.clone(),
                    metadata,
                    image_meta: None,
                }),
            );
        }
    }

    Ok(entries)
}

// --- ZIP Archive ---

const ZIP_LOCAL_HEADER_SIZE: usize = 30;

struct ZipFileEntry {
    file: Arc<File>,
    header_start: u64,
    compressed_size: usize,
    uncompressed_size: usize,
    compression_method: u16,
}

impl FileEntry for ZipFileEntry {
    fn read(&self) -> Result<Vec<u8>, String> {
        let mut header = [0u8; ZIP_LOCAL_HEADER_SIZE];
        read_exact_at(&self.file, &mut header, self.header_start).map_err(|e| e.to_string())?;
        if !header.starts_with(b"PK\x03\x04") {
            return Err("Invalid zip local file header".to_string());
        }
        let name_length = u16::from_le_bytes([header[26], header[27]]) as u64;
        let extra_length = u16::from_le_bytes([header[28], header[29]]) as u64;
        let data_start =
            self.header_start + ZIP_LOCAL_HEADER_SIZE as u64 + name_length + extra_length;
        let mut raw = vec![0u8; self.compressed_size];
        read_exact_at(&self.file, &mut raw, data_start).map_err(|e| e.to_string())?;

        match self.compression_method {
            0 => Ok(raw),
            8 => {
                let mut out = vec![0u8; self.uncompressed_size];
                deflate_decompress_exact(&raw, &mut out)?;
                Ok(out)
            }
            m => Err(format!("Unsupported zip compression method {}", m)),
        }
    }
}

#[derive(Default)]
struct ZipDirBuilder {
    subdirs: Vec<String>,
    subdirs_seen: HashSet<String>,
    files: Vec<String>,
    files_seen: HashSet<String>,
}

fn parse_zip(file: File, path: &Path) -> Result<Entries, String> {
    let zip = zip::ZipArchive::new(BufReader::new(file)).map_err(|e| e.to_string())?;
    let path_str = path.to_string_lossy();
    let is_pl_rebuild = path_str.contains("PL_Rebuilding") && path_str.contains("def");
    let is_dlc_support = path_str.contains("dlcsupport");

    let read_file = File::open(path).map_err(|e| e.to_string())?;
    let file_arc = Arc::new(read_file);
    let mut entries = Entries::new(0);

    let mut dir_tree: HashMap<String, ZipDirBuilder> = HashMap::default();

    for i in 0..zip.len() {
        // `by_index` would read every local header, which is slow on a large uncached archive.
        let zfile = zip.by_index_data(i).map_err(|e| e.to_string())?;
        let mut name = match zfile.name() {
            Ok(name) => name.into_owned(),
            Err(_) => String::from_utf8_lossy(zfile.name_raw()).into_owned(),
        };

        if (is_pl_rebuild || is_dlc_support) && name.contains('/') {
            name = name.split('/').skip(1).collect::<Vec<_>>().join("/");
        }

        let path_obj = Path::new(&name);
        let parent = path_obj
            .parent()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        let parent = if parent == "." { String::new() } else { parent };
        let filename = path_obj
            .file_name()
            .map(|f| f.to_string_lossy().to_string())
            .unwrap_or_default();

        if !filename.is_empty() {
            let entry = dir_tree.entry(parent).or_default();
            if zfile.size() > 0 {
                if entry.files_seen.insert(filename.clone()) {
                    entry.files.push(filename);
                }
            } else if entry.subdirs_seen.insert(filename.clone()) {
                entry.subdirs.push(filename);
            }
        }

        let compression_method = match zfile.compression() {
            zip::CompressionMethod::Stored => 0,
            zip::CompressionMethod::Deflated => 8,
            _ => 99,
        };

        if zfile.size() > 0 {
            let hash = city64(&name, 0);
            entries.files.insert(
                hash,
                Arc::new(ZipFileEntry {
                    file: file_arc.clone(),
                    header_start: zfile.header_start(),
                    compressed_size: zfile.compressed_size() as usize,
                    uncompressed_size: zfile.size() as usize,
                    compression_method,
                }),
            );
        }
    }

    for (dir_name, builder) in dir_tree {
        let hash = city64(&dir_name, 0);
        entries.directories.insert(
            hash,
            DirectoryEntry {
                hash,
                subdirectories: builder.subdirs,
                files: builder.files,
            },
        );
    }

    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::{
        decompress_deflate, decompress_zlib, open_archive, EntryV2Metadata, FileEntry,
        ScsV2FileEntry, ZipFileEntry, ZIP_LOCAL_HEADER_SIZE,
    };
    use flate2::write::{DeflateEncoder, ZlibEncoder};
    use flate2::Compression;
    use rayon::prelude::*;
    use std::fs::File;
    use std::io::Write;
    use std::sync::Arc;

    #[test]
    fn reads_stored_and_deflated_files_from_a_zip() {
        let path = std::env::temp_dir().join(format!("scs-parser-{}.zip", std::process::id()));
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).expect("temp file"));
        let text = "city_data : city.riga {}\n".repeat(50);
        for (name, method) in [
            ("def/stored.sii", zip::CompressionMethod::Stored),
            ("def/deflated.sii", zip::CompressionMethod::Deflated),
        ] {
            let options = zip::write::SimpleFileOptions::default().compression_method(method);
            zip.start_file(name, options).expect("start file");
            zip.write_all(text.as_bytes()).expect("write file");
        }
        zip.finish().expect("finish zip");

        let entries = open_archive(&path).expect("open archive");
        let directory = entries.get_directory("def").expect("def directory");
        assert_eq!(directory.files, ["stored.sii", "deflated.sii"]);
        for name in ["def/stored.sii", "def/deflated.sii"] {
            let data = entries.get_file(name).expect("file").read().expect("read");
            assert_eq!(data, text.as_bytes(), "{name}");
        }
        drop(entries);
        std::fs::remove_file(path).expect("remove temp file");
    }

    #[test]
    fn reads_zip_entries_concurrently_and_dedups_directory_preserving_order() {
        let path = std::env::temp_dir().join(format!(
            "PL_Rebuilding_def_concurrent_{}.zip",
            std::process::id()
        ));
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).expect("temp file"));
        let expected: Vec<(String, Vec<u8>)> = (0..64)
            .map(|i| {
                let name = format!("map/sec_{i:03}.base");
                let payload = format!("sector-{i}-").repeat(200 + i * 7).into_bytes();
                (name, payload)
            })
            .collect();
        let deflated = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, payload) in &expected {
            zip.start_file(format!("a/{name}"), deflated)
                .expect("start file");
            zip.write_all(payload).expect("write file");
        }
        // After stripping the leading prefix, this collides with `map/sec_000.base`
        // and must not produce a duplicate entry in the directory listing.
        zip.start_file(format!("b/{}", expected[0].0), deflated)
            .expect("dup file");
        zip.write_all(&expected[0].1).expect("write dup");
        zip.finish().expect("finish zip");

        let entries = open_archive(&path).expect("open archive");
        let dir = entries.get_directory("map").expect("map dir");
        let expected_names: Vec<String> = (0..64).map(|i| format!("sec_{i:03}.base")).collect();
        assert_eq!(dir.files, expected_names);

        expected.par_iter().for_each(|(name, payload)| {
            let entry = entries.get_file(name).expect("entry");
            for _ in 0..4 {
                assert_eq!(entry.read().expect("read"), *payload);
            }
        });

        drop(entries);
        std::fs::remove_file(path).expect("remove temp file");
    }

    #[test]
    fn decompress_zlib_and_deflate_handle_exact_oversized_and_undersized_hints() {
        let payload = b"scs-hashfs-payload-".repeat(300);

        let mut ze = ZlibEncoder::new(Vec::new(), Compression::default());
        ze.write_all(&payload).unwrap();
        let zlib_bytes = ze.finish().unwrap();

        let mut de = DeflateEncoder::new(Vec::new(), Compression::default());
        de.write_all(&payload).unwrap();
        let deflate_bytes = de.finish().unwrap();

        for hint in [0, 16, payload.len() - 1, payload.len(), payload.len() + 128] {
            assert_eq!(
                decompress_zlib(&zlib_bytes, hint).expect("zlib"),
                payload,
                "zlib hint={hint}"
            );
            assert_eq!(
                decompress_deflate(&deflate_bytes, hint).expect("deflate"),
                payload,
                "deflate hint={hint}"
            );
        }

        assert!(decompress_zlib(b"not-zlib", 16).is_err());
        assert!(decompress_deflate(b"\xff\xff\xff", 16).is_err());
    }

    #[test]
    fn read_start_matches_a_full_read_without_touching_the_rest_of_the_file() {
        let path =
            std::env::temp_dir().join(format!("scs-parser-read-start-{}.bin", std::process::id()));
        let mut state = 1u32;
        let payload: Vec<u8> = std::iter::repeat_with(|| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 24) as u8
        })
        .take(100_000)
        .collect();
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&payload).unwrap();
        let zlib = encoder.finish().unwrap();
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&payload).unwrap();
        let deflate = encoder.finish().unwrap();

        for (compression, stored) in [(0, &payload), (1, &zlib), (2, &deflate)] {
            let entry = |stored_size: usize| {
                std::fs::write(&path, [b"skip", &stored[..stored_size]].concat()).unwrap();
                ScsV2FileEntry {
                    file: Arc::new(File::open(&path).unwrap()),
                    metadata: EntryV2Metadata {
                        offset: 4,
                        compressed_size: stored.len() as u32,
                        uncompressed_size: payload.len() as u32,
                        compression,
                    },
                    image_meta: None,
                }
            };
            let whole = entry(stored.len());
            for length in [0, 1, 72, 50_000, payload.len(), payload.len() + 1] {
                assert_eq!(
                    whole.read_start(length).expect("start"),
                    payload[..length.min(payload.len())],
                    "compression={compression} length={length}"
                );
            }
            drop(whole);
            if compression != 2 {
                let cut_short = entry(8 * 1024);
                assert!(cut_short.read().is_err());
                assert_eq!(cut_short.read_start(72).expect("start"), payload[..72]);
            }
        }
        std::fs::remove_file(path).expect("remove temp file");
    }

    fn gdeflate_stored_entry(payload: &[u8]) -> Vec<u8> {
        assert!(!payload.is_empty() && payload.len() <= 32);
        let mut raw = vec![0u8; 12];
        // num_tiles = 1
        raw[2..4].copy_from_slice(&1u16.to_le_bytes());
        // Stream 0 packet: BFINAL=1 (1b), BTYPE=00 (2b), len (16b), payload[0] (8b).
        let packet0 = 1u32 | ((payload.len() as u32) << 3) | ((payload[0] as u32) << 19);
        raw.extend_from_slice(&packet0.to_le_bytes());
        // Remaining bytes are popped from streams 1..len, one 32-bit packet each.
        for &b in &payload[1..] {
            raw.extend_from_slice(&(b as u32).to_le_bytes());
        }
        // Trailing 4-byte slack so libdeflate's 32-bit lookahead never reads past end.
        raw.extend_from_slice(&0u32.to_le_bytes());
        raw
    }

    #[test]
    fn gdeflate_short_tile_zero_fills_instead_of_leaking_previous_entry() {
        let path = std::env::temp_dir().join(format!(
            "scs-parser-gdeflate-short-{}.bin",
            std::process::id()
        ));
        let alpha = gdeflate_stored_entry(b"Alpha");
        let gamma = gdeflate_stored_entry(b"Gamma");
        let short_b = gdeflate_stored_entry(b"B");

        let mut blob = Vec::new();
        let alpha_off = blob.len() as u64;
        blob.extend_from_slice(&alpha);
        let gamma_off = blob.len() as u64;
        blob.extend_from_slice(&gamma);
        let short_off = blob.len() as u64;
        blob.extend_from_slice(&short_b);
        std::fs::write(&path, &blob).expect("write temp blob");

        let file = Arc::new(File::open(&path).expect("open temp blob"));
        let make_entry = |offset, compressed_size, uncompressed_size| ScsV2FileEntry {
            file: file.clone(),
            metadata: EntryV2Metadata {
                offset,
                compressed_size,
                uncompressed_size,
                compression: 3,
            },
            image_meta: None,
        };

        let first = make_entry(alpha_off, alpha.len() as u32, 5)
            .read()
            .expect("read alpha");
        assert_eq!(first, b"Alpha");

        let second_after_alpha = make_entry(short_off, short_b.len() as u32, 5)
            .read()
            .expect("read short after alpha");
        assert_eq!(second_after_alpha, b"B\0\0\0\0");

        let third = make_entry(gamma_off, gamma.len() as u32, 5)
            .read()
            .expect("read gamma");
        assert_eq!(third, b"Gamma");

        let second_after_gamma = make_entry(short_off, short_b.len() as u32, 5)
            .read()
            .expect("read short after gamma");
        assert_eq!(second_after_gamma, b"B\0\0\0\0");

        drop(file);
        std::fs::remove_file(path).expect("remove temp blob");
    }

    #[test]
    fn zip_entry_rejects_mismatched_declared_uncompressed_size() {
        let path =
            std::env::temp_dir().join(format!("scs-parser-zip-exact-{}.bin", std::process::id()));
        let payload = b"hello world";
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
        enc.write_all(payload).unwrap();
        let compressed = enc.finish().unwrap();
        let mut local_file = b"PK\x03\x04".to_vec();
        local_file.resize(ZIP_LOCAL_HEADER_SIZE, 0);
        local_file.extend(&compressed);
        std::fs::write(&path, &local_file).expect("write compressed");

        let file = Arc::new(File::open(&path).expect("open compressed"));
        let make_zip_entry = |declared_size| ZipFileEntry {
            file: file.clone(),
            header_start: 0,
            compressed_size: compressed.len(),
            uncompressed_size: declared_size,
            compression_method: 8,
        };

        assert!(make_zip_entry(1).read().is_err());
        assert_eq!(make_zip_entry(payload.len()).read().unwrap(), payload);
        assert!(make_zip_entry(payload.len() + 9).read().is_err());

        drop(file);
        std::fs::remove_file(path).expect("remove compressed");
    }
}
