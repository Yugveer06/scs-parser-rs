use byteorder::{LittleEndian, ReadBytesExt};
use png::Encoder;

pub fn parse_dds(buffer: &[u8], sdf_data: Option<&Vec<Vec<f64>>>) -> Option<Vec<u8>> {
    if buffer.len() < 128 || &buffer[0..4] != b"DDS " {
        return None;
    }

    let mut cursor = &buffer[4..];
    let size = cursor.read_u32::<LittleEndian>().ok()?;
    if size != 124 {
        return None;
    }

    let header_flags = cursor.read_u32::<LittleEndian>().ok()?;
    let height = cursor.read_u32::<LittleEndian>().ok()?;
    let width = cursor.read_u32::<LittleEndian>().ok()?;
    let _pitch = cursor.read_u32::<LittleEndian>().ok()?;
    let _depth = cursor.read_u32::<LittleEndian>().ok()?;
    let _mip_count = cursor.read_u32::<LittleEndian>().ok()?;

    // Skip reserved1 (11 u32s = 44 bytes)
    let mut cursor = &buffer[76..];
    let _pf_size = cursor.read_u32::<LittleEndian>().ok()?;
    let pf_flags = cursor.read_u32::<LittleEndian>().ok()?;
    let four_cc = &buffer[84..88];
    let bits_per_pixel = u32::from_le_bytes(buffer[88..92].try_into().ok()?);

    let (format_str, data_offset) = if four_cc == b"DX10" && buffer.len() >= 148 {
        let dxgi_format = u32::from_le_bytes([buffer[128], buffer[129], buffer[130], buffer[131]]);
        let fmt = match dxgi_format {
            70..=72 => "BC1",
            73..=75 => "BC2",
            76..=78 => "BC3",
            97..=99 => "BC7",
            87..=92 => "BGRA8",
            _ => "unknown",
        };
        (fmt, 148)
    } else {
        let fmt = match four_cc {
            b"DXT1" => "BC1",
            b"DXT3" => "BC2",
            b"DXT5" => "BC3",
            b"BC7 " => "BC7",
            _ => "BGRA8",
        };
        (fmt, 128)
    };

    let data = &buffer[data_offset..];
    let w = width as usize;
    let h = height as usize;

    // Textures from HashFS v2 have no header flags, and their rows can be padded.
    let decode_uncompressed = |bytes_per_pixel: usize| {
        let mut rgba = if header_flags == 0 {
            unpack_padded_bgra(data, w, h)
        } else {
            unpack_bgra(data, w, h, bytes_per_pixel)?
        };
        if let Some(sdf) = sdf_data {
            apply_sdf(&mut rgba, sdf);
        }
        Some(rgba)
    };

    let decode_u32_to_bytes = |u32_slice: &[u32]| -> Vec<u8> {
        let mut out = vec![0u8; u32_slice.len() * 4];
        for (i, &val) in u32_slice.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&val.to_le_bytes());
        }
        out
    };

    let rgba_data = if pf_flags == 0x4 {
        match format_str {
            "BC1" => {
                let required = (w * h) / 2;
                if data.len() < required {
                    return None;
                }
                let mut out_u32 = vec![0u32; w * h];
                texture2ddecoder::decode_bc1(&data[..required], w, h, &mut out_u32).ok()?;
                decode_u32_to_bytes(&out_u32)
            }
            "BC2" => {
                let required = w * h;
                if data.len() < required {
                    return None;
                }
                let mut out_u32 = vec![0u32; w * h];
                texture2ddecoder::decode_bc2(&data[..required], w, h, &mut out_u32).ok()?;
                decode_u32_to_bytes(&out_u32)
            }
            "BC3" => {
                let required = w * h;
                if data.len() < required {
                    return None;
                }
                let mut out_u32 = vec![0u32; w * h];
                texture2ddecoder::decode_bc3(&data[..required], w, h, &mut out_u32).ok()?;
                decode_u32_to_bytes(&out_u32)
            }
            "BC7" => {
                let mut out_u32 = vec![0u32; w * h];
                texture2ddecoder::decode_bc7(data, w, h, &mut out_u32).ok()?;
                decode_u32_to_bytes(&out_u32)
            }
            "BGRA8" => decode_uncompressed(4)?,
            _ => return None,
        }
    } else if (pf_flags & 0x41) == 0x41 || (pf_flags & 0x40 != 0 && bits_per_pixel == 24) {
        decode_uncompressed(bits_per_pixel as usize / 8)?
    } else {
        return None;
    };

    // Encode RGBA buffer as PNG
    let mut png_bytes = Vec::new();
    let mut encoder = Encoder::new(&mut png_bytes, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().ok()?;
    writer.write_image_data(&rgba_data).ok()?;
    drop(writer);

    Some(png_bytes)
}

fn closest_power_of_2(n: usize) -> usize {
    if n == 0 {
        return 1;
    }
    let lg = (n as f64).log2().floor() as u32;
    2usize.pow(lg)
}

fn clamp(v: f64, min: f64, max: f64) -> f64 {
    v.max(min).min(max)
}

fn smoothstep(edge0: f64, edge1: f64, x: f64) -> f64 {
    let t = clamp((x - edge0) / (edge1 - edge0), 0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn unpack_bgra(data: &[u8], w: usize, h: usize, bytes_per_pixel: usize) -> Option<Vec<u8>> {
    if !matches!(bytes_per_pixel, 3 | 4) {
        return None;
    }
    let pixels = data.get(..w * h * bytes_per_pixel)?;
    Some(
        pixels
            .chunks_exact(bytes_per_pixel)
            .flat_map(|p| [p[2], p[1], p[0], p.get(3).copied().unwrap_or(255)])
            .collect(),
    )
}

fn unpack_padded_bgra(rgba: &[u8], w: usize, h: usize) -> Vec<u8> {
    let width = closest_power_of_2(w);
    let height = closest_power_of_2(h);

    let mut bytes = vec![0u8; 4 * width * height];
    let factor = (rgba.len() as f64 / bytes.len() as f64).ceil() as usize;

    for i in 0..height {
        let src_start = i * 4 * width * factor;
        if src_start >= rgba.len() {
            break;
        }
        let src_end = std::cmp::min(rgba.len(), (i + 1) * 4 * width * factor);
        let dst_start = i * 4 * width;
        let dst_end = std::cmp::min(bytes.len(), dst_start + (src_end - src_start));
        bytes[dst_start..dst_end]
            .copy_from_slice(&rgba[src_start..src_start + (dst_end - dst_start)]);
    }

    // Swap B and R channels to get RGBA
    for i in (0..bytes.len()).step_by(4) {
        if i + 2 < bytes.len() {
            bytes.swap(i, i + 2);
        }
    }

    // Pad/truncate to match the encoder's declared (original, possibly
    // non-power-of-2) dimensions. A few icons (e.g. ETS2's road_sr_e763 and
    // road_border_ico) have textures whose pitch only matches a
    // power-of-2-rounded-down width/height, which can leave this buffer
    // short. Padding avoids failing the strict PNG encoder below.
    let full_size = 4 * w * h;
    bytes.resize(full_size, 0);

    bytes
}

fn apply_sdf(bytes: &mut [u8], sdf: &[Vec<f64>]) {
    if sdf.len() >= 5 {
        let r_color = &sdf[1];
        let g_color = &sdf[2];
        let b_color = &sdf[3];
        let a_color = &sdf[4];
        let smoothness = 0.1;

        let calc_color = |dist: f64, rgba: &[f64]| -> [f64; 4] {
            let smoothed = smoothstep(0.5 - smoothness, 0.5 + smoothness, dist / 255.0) * 255.0;
            let mut out = [0.0; 4];
            for k in 0..4.min(rgba.len()) {
                let gamma = clamp(rgba[k].powf(1.0 / 2.2), 0.0, 1.0);
                out[k] = smoothed * gamma;
            }
            out
        };

        for i in (0..bytes.len()).step_by(4) {
            let r = bytes[i] as f64;
            let g = bytes[i + 1] as f64;
            let b = bytes[i + 2] as f64;
            let a = bytes[i + 3] as f64;

            let c1 = calc_color(r, r_color);
            let c2 = calc_color(g, g_color);
            let c3 = calc_color(b, b_color);
            let c4 = calc_color(a, a_color);

            bytes[i] = clamp(c1[0] + c2[0] + c3[0] + c4[0], 0.0, 255.0) as u8;
            bytes[i + 1] = clamp(c1[1] + c2[1] + c3[1] + c4[1], 0.0, 255.0) as u8;
            bytes[i + 2] = clamp(c1[2] + c2[2] + c3[2] + c4[2], 0.0, 255.0) as u8;
            bytes[i + 3] = clamp(c1[3] + c2[3] + c3[3] + c4[3], 0.0, 255.0) as u8;
        }
    }
}
