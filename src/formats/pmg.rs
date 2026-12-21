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

pub fn parse_model_pmg(buffer: &[u8]) -> Result<ModelDescription, String> {
    if buffer.len() < 64 {
        return Err("PMG buffer too short".to_string());
    }

    let magic = &buffer[1..4];
    if magic != b"Pmg" && magic != b"gmP" {
        return Err("unexpected PMG magic signature".to_string());
    }

    let mut cursor = &buffer[28..];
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
