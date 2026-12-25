use byteorder::{LittleEndian, ReadBytesExt};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelDescription {
    pub center: Vec2,
    pub start: Vec2,
    pub end: Vec2,
    pub height: f32,
}

/// `parse_model_pmg` needs only this many bytes from the start of the file.
pub const PMG_HEADER_SIZE: usize = 72;

pub fn parse_model_pmg(buffer: &[u8]) -> Result<ModelDescription, String> {
    if buffer.len() < PMG_HEADER_SIZE {
        return Err("PMG buffer too short".to_string());
    }

    let magic = &buffer[1..4];
    if magic != b"Pmg" && magic != b"gmP" {
        return Err("unexpected PMG magic signature".to_string());
    }

    let mut cursor = &buffer[32..];
    let cx = cursor
        .read_f32::<LittleEndian>()
        .map_err(|e| e.to_string())?;
    let _cy = cursor
        .read_f32::<LittleEndian>()
        .map_err(|e| e.to_string())?;
    let cz = cursor
        .read_f32::<LittleEndian>()
        .map_err(|e| e.to_string())?;
    let _diag = cursor
        .read_f32::<LittleEndian>()
        .map_err(|e| e.to_string())?;

    let sx = cursor
        .read_f32::<LittleEndian>()
        .map_err(|e| e.to_string())?;
    let sy = cursor
        .read_f32::<LittleEndian>()
        .map_err(|e| e.to_string())?;
    let sz = cursor
        .read_f32::<LittleEndian>()
        .map_err(|e| e.to_string())?;

    let ex = cursor
        .read_f32::<LittleEndian>()
        .map_err(|e| e.to_string())?;
    let ey = cursor
        .read_f32::<LittleEndian>()
        .map_err(|e| e.to_string())?;
    let ez = cursor
        .read_f32::<LittleEndian>()
        .map_err(|e| e.to_string())?;

    Ok(ModelDescription {
        center: Vec2 { x: cx, y: cz },
        start: Vec2 { x: sx, y: sz },
        end: Vec2 { x: ex, y: ez },
        height: ey - sy,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_ground_box_and_height() {
        let mut buffer = vec![0x15];
        buffer.extend_from_slice(b"gmP");
        buffer.extend_from_slice(&[0xff; 28]);
        for value in [1.0f32, 5.0, 2.0, 9.0, -3.0, -1.0, -4.0, 7.0, 11.0, 6.0] {
            buffer.extend_from_slice(&value.to_le_bytes());
        }
        let model = parse_model_pmg(&buffer).unwrap();
        assert_eq!((model.center.x, model.center.y), (1.0, 2.0));
        assert_eq!((model.start.x, model.start.y), (-3.0, -4.0));
        assert_eq!((model.end.x, model.end.y), (7.0, 6.0));
        assert_eq!(model.height, 12.0);
    }
}
