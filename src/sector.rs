use crate::details::{
    BusStopDetail, DetailBody, DetailRecord, FacilityDetail, GarageDetail, GateDetail,
    PrefabDetail, RoadDetail, SignAttribute, SignAttributeValue, SignBoardOverride, SignDetail,
    SignTemplateItem, TrafficRuleDetail, TunnelDetail,
};
use crate::formats::token_to_string;
use crate::types::{
    Building, Checkpoint, CityArea, CompanyItem, Curve, CurveSubcurve, Cutscene, FerryItem, Item,
    MapArea, MapOverlayInternal, Model, Node, Prefab, Railing, Road, Scale, Sign, Terrain, Token,
    TrajectoryItem, Trigger, Uid,
};
use std::f64::consts::PI;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

// struct definitions derived from
// https://github.com/dariowouters/ts-map/blob/master/docs/structures/base/875/base-template.bt
// https://github.com/sk-zk/map-docs/wiki/Map-format

pub struct SectorItems {
    pub items: Vec<Item>,
    pub nodes: Vec<Node>,
    pub detail: Vec<DetailRecord>,
}

struct Buf<'a> {
    data: &'a [u8],
    pos: usize,
    surface_probe: Option<Vec<SurfaceProbe>>,
    detail: Option<DetailBody>,
    details: Vec<DetailRecord>,
}

impl<'a> Buf<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            surface_probe: None,
            detail: None,
            details: Vec::new(),
        }
    }

    fn u8(&mut self) -> Result<u8, String> {
        let v = *self.data.get(self.pos).ok_or("eof")?;
        self.pos += 1;
        Ok(v)
    }

    fn i8(&mut self) -> Result<i8, String> {
        Ok(self.u8()? as i8)
    }

    fn u16(&mut self) -> Result<u16, String> {
        let b = self
            .data
            .get(self.pos..self.pos + 2)
            .ok_or("eof")?
            .try_into()
            .unwrap();
        self.pos += 2;
        Ok(u16::from_le_bytes(b))
    }

    fn i16(&mut self) -> Result<i16, String> {
        Ok(self.u16()? as i16)
    }

    fn u32(&mut self) -> Result<u32, String> {
        let b = self
            .data
            .get(self.pos..self.pos + 4)
            .ok_or("eof")?
            .try_into()
            .unwrap();
        self.pos += 4;
        Ok(u32::from_le_bytes(b))
    }

    fn i32(&mut self) -> Result<i32, String> {
        Ok(self.u32()? as i32)
    }

    fn u64(&mut self) -> Result<u64, String> {
        let b = self
            .data
            .get(self.pos..self.pos + 8)
            .ok_or("eof")?
            .try_into()
            .unwrap();
        self.pos += 8;
        Ok(u64::from_le_bytes(b))
    }

    fn f32(&mut self) -> Result<f32, String> {
        Ok(f32::from_bits(self.u32()?))
    }

    fn bytes(&mut self, n: usize) -> Result<&'a [u8], String> {
        let s = self.data.get(self.pos..self.pos + n).ok_or("eof")?;
        self.pos += n;
        Ok(s)
    }

    fn skip(&mut self, n: usize) -> Result<(), String> {
        self.bytes(n).map(|_| ())
    }

    fn token64(&mut self) -> Result<String, String> {
        Ok(token_to_string(self.u64()?))
    }

    fn token(&mut self) -> Result<Token, String> {
        self.u64().map(Token)
    }

    fn uid(&mut self) -> Result<Uid, String> {
        self.u64().map(Uid)
    }

    // length-prefixed (u64) string
    fn uint64_string(&mut self) -> Result<String, String> {
        let len = self.u64()?;
        if len == 0 {
            return Ok(String::new());
        }
        let bytes = self.bytes(len as usize)?;
        Ok(String::from_utf8_lossy(bytes).into_owned())
    }

    fn float3(&mut self) -> Result<[f32; 3], String> {
        Ok([self.f32()?, self.f32()?, self.f32()?])
    }

    fn float4(&mut self) -> Result<[f32; 4], String> {
        Ok([self.f32()?, self.f32()?, self.f32()?, self.f32()?])
    }

    fn array_count<T, F: FnMut(&mut Self) -> Result<T, String>>(
        &mut self,
        mut f: F,
    ) -> Result<Vec<T>, String> {
        let count = self.u32()? as usize;
        let remaining = if self.pos <= self.data.len() {
            self.data.len() - self.pos
        } else {
            0
        };
        let cap = count.min(remaining).min(65536);
        let mut out = Vec::with_capacity(cap);
        for _ in 0..count {
            out.push(f(self)?);
        }
        Ok(out)
    }
}

// 0i03a/0i03b are the "center kerb" curve subcurve model tokens (base-38).
const CENTER_KERB_A: &str = "0i03a";
const CENTER_KERB_B: &str = "0i03b";

struct RawItem {
    uid: u64,
    kdop_min: [f32; 5],
    kdop_max: [f32; 5],
    flags: u32,
    body: RawBody,
}

enum RawBody {
    Terrain {
        start_node_uid: u64,
        end_node_uid: u64,
        length: f32,
    },
    Building {
        scheme: String,
        start_node_uid: u64,
        end_node_uid: u64,
    },
    Road {
        dlc_guard: u8,
        road_look: String,
        start_node_uid: u64,
        end_node_uid: u64,
        length: f32,
        railings: [Railing; 3],
        has_any_railing: bool,
    },
    Prefab {
        model: String,
        node_uids: Vec<u64>,
        origin_index: u16,
    },
    Model {
        token: String,
        node_uid: u64,
        scale: [f32; 3],
    },
    Company {
        overlay_name: String,
        city_name: String,
        prefab_uid: u64,
        node_uid: u64,
    },
    MapOverlay {
        name: String,
        node_uid: u64,
    },
    Ferry {
        ferry_port: String,
        prefab_uid: u64,
        node_uid: u64,
    },
    City {
        token: String,
        width: f32,
        height: f32,
    },
    Trigger {
        actions: Vec<(String, Vec<String>)>,
        node_uids: Vec<u64>,
    },
    Sign {
        token: String,
        node_uid: u64,
        text_items: Vec<String>,
    },
    Curve {
        start_node_uid: u64,
        end_node_uid: u64,
        subcurves: Vec<(String, String, usize)>,
    },
    TrajectoryItem {
        node_uids: Vec<u64>,
        checkpoints: Vec<(String, String)>,
    },
    MapArea {
        node_uids: Vec<u64>,
        color_index: u32,
    },
    Cutscene {
        node_uid: u64,
        tags: Vec<String>,
        action_string_params: Vec<String>,
    },
    Compound {
        child_items: Vec<RawItem>,
        child_nodes: Vec<RawNode>,
    },
    Other,
}

struct RawNode {
    uid: u64,
    pos: [i32; 3],
    rot: [f32; 4],
    backward_item_uid: u64,
    forward_item_uid: u64,
    forward_country_id: u8,
    backward_country_id: u8,
}

struct QuadInfo {
    _materials_count: usize,
    _materials_rot: usize,
    _colors_count: usize,
    _storage_count: usize,
    _offsets_count: usize,
    _normals_count: usize,
}

fn decode_quad_info(b: &mut Buf) -> Result<QuadInfo, String> {
    let materials_count = b.u16()? as usize;
    for _ in 0..materials_count {
        b.token64()?;
        b.u16()?;
    }
    let colors_count = b.u16()? as usize;
    b.skip(colors_count * 4)?;
    b.u16()?; // sizeX
    b.u16()?; // sizeY
    let storage_count = b.u32()? as usize;
    b.skip(storage_count * 4)?;
    let offsets_count = b.u32()? as usize;
    for _ in 0..offsets_count {
        b.u16()?;
        b.u16()?;
        b.float3()?;
    }
    let normals_count = b.u32()? as usize;
    for _ in 0..normals_count {
        b.u16()?;
        b.u16()?;
        b.float3()?;
    }
    Ok(QuadInfo {
        _materials_count: materials_count,
        _materials_rot: materials_count * 2,
        _colors_count: colors_count,
        _storage_count: storage_count,
        _offsets_count: offsets_count,
        _normals_count: normals_count,
    })
}

fn decode_vegetation_spheres(b: &mut Buf) -> Result<(), String> {
    let count = b.u32()? as usize;
    for _ in 0..count {
        b.float3()?;
        b.f32()?;
        b.u32()?;
    }
    Ok(())
}

fn decode_terrain_body(
    b: &mut Buf,
    grids: Option<&mut Vec<GridProbe>>,
) -> Result<(u64, u64, f32), String> {
    let start_node_uid = b.u64()?;
    let end_node_uid = b.u64()?;
    b.float3()?; // node0Offset
    b.float3()?; // node1Offset
    let length = b.f32()?;
    if version_format() > 901 {
        b.f32()?; // previousLength
    }
    b.u32()?; // randomSeed
    for _ in 0..3 {
        b.token64()?;
        b.u16()?;
    }
    for _ in 0..2 {
        b.u16()?; // size
        b.token64()?; // profile
        b.f32()?; // coef
        b.token64()?; // prevProfile
        b.f32()?; // prevCoef
        for _ in 0..3 {
            b.token64()?;
            b.u16()?;
            b.u8()?;
            b.u8()?;
            b.u16()?;
            b.u16()?;
        }
        b.u16()?; // dvdm
        b.u16()?; // dvd
    }
    decode_vegetation_spheres(b)?;
    if let Some(grids) = grids {
        grids.push(read_grid_probe(b)?);
        grids.push(read_grid_probe(b)?);
    } else {
        decode_quad_info(b)?;
        decode_quad_info(b)?;
    }
    b.token64()?; // rightEdge
    b.token64()?; // rightEdgeLook
    b.token64()?; // leftEdge
    b.token64()?; // leftEdgeLook
    Ok((start_node_uid, end_node_uid, length))
}

fn decode_building_body(b: &mut Buf) -> Result<(String, u64, u64), String> {
    let scheme = b.token64()?;
    b.token64()?; // lookOverride
    let start_node_uid = b.u64()?;
    let end_node_uid = b.u64()?;
    b.f32()?; // length
    b.u32()?; // seed
    b.f32()?; // stretchCoef
    let height_offsets = b.array_count(|b| b.f32())?;
    let _ = height_offsets.len();
    Ok((scheme, start_node_uid, end_node_uid))
}

fn decode_road_body(
    b: &mut Buf,
) -> Result<(u8, String, u64, u64, f32, [Railing; 3], bool), String> {
    let flags1 = b.u8()?;
    let dlc_guard = b.u8()?;
    let flags2 = b.u16()?;
    let road_look = b.token()?;
    let (right_lanes_variant, left_lanes_variant) = if version_format() > 893 {
        (b.token()?, b.token()?)
    } else {
        (Token(0), Token(0))
    };
    let right_template_variant = b.token()?;
    let left_template_variant = b.token()?;
    let right_edge_right = b.token()?;
    let right_edge_left = b.token()?;
    let left_edge_right = b.token()?;
    let left_edge_left = b.token()?;
    let right_profile = b.token()?;
    let right_profile_coef = b.f32()?;
    let left_profile = b.token()?;
    let left_profile_coef = b.f32()?;
    let right_template_look = b.token()?;
    let left_template_look = b.token()?;
    let material = b.token()?;
    let mut railings: [Railing; 3] = [
        Railing {
            right_railing: String::new(),
            right_railing_offset: 0,
            left_railing: String::new(),
            left_railing_offset: 0,
        },
        Railing {
            right_railing: String::new(),
            right_railing_offset: 0,
            left_railing: String::new(),
            left_railing_offset: 0,
        },
        Railing {
            right_railing: String::new(),
            right_railing_offset: 0,
            left_railing: String::new(),
            left_railing_offset: 0,
        },
    ];
    let mut has_any_railing = false;
    for r in railings.iter_mut() {
        r.right_railing = b.token64()?;
        r.right_railing_offset = b.i16()?;
        r.left_railing = b.token64()?;
        r.left_railing_offset = b.i16()?;
        if !r.right_railing.is_empty()
            || !r.left_railing.is_empty()
            || r.right_railing_offset != 0
            || r.left_railing_offset != 0
        {
            has_any_railing = true;
        }
    }
    let right_road_height = b.i32()?;
    let left_road_height = b.i32()?;
    let start_node_uid = b.u64()?;
    let end_node_uid = b.u64()?;
    let length = b.f32()?;
    b.detail = Some(DetailBody::Road(RoadDetail {
        flags1,
        flags2,
        material,
        start_node_uid: Uid(start_node_uid),
        end_node_uid: Uid(end_node_uid),
        road_look,
        dlc_guard,
        length,
        right_lanes_variant,
        left_lanes_variant,
        right_template_variant,
        left_template_variant,
        right_edge_right,
        right_edge_left,
        left_edge_right,
        left_edge_left,
        right_profile,
        right_profile_coef,
        left_profile,
        left_profile_coef,
        right_template_look,
        left_template_look,
        right_road_height,
        left_road_height,
    }));
    Ok((
        dlc_guard,
        token_to_string(road_look.0),
        start_node_uid,
        end_node_uid,
        length,
        railings,
        has_any_railing,
    ))
}

fn decode_prefab_body(b: &mut Buf) -> Result<(String, Vec<u64>, u16), String> {
    let model = b.token()?;
    let variant = b.token()?;
    let parts = b.array_count(|b| b.token())?;
    let node_uids = b.array_count(|b| b.u64())?;
    let connected_item_uids = b.array_count(|b| b.uid())?;
    let ferry_link = b.uid()?;
    let origin_index = b.u16()?;
    let mut node_terrain = Vec::with_capacity(node_uids.len());
    for _ in 0..node_uids.len() {
        node_terrain.push((b.token()?, b.f32()?));
    }
    let semaphore_profile = b.token()?;
    b.detail = Some(DetailBody::Prefab(PrefabDetail {
        semaphore_profile,
        model,
        variant,
        parts,
        node_uids: node_uids.iter().copied().map(Uid).collect(),
        connected_item_uids,
        ferry_link,
        origin_index,
        node_terrain,
    }));
    Ok((token_to_string(model.0), node_uids, origin_index))
}

fn decode_model_body(b: &mut Buf) -> Result<(String, u64, [f32; 3]), String> {
    let token = b.token64()?;
    b.token64()?; // look
    b.token64()?; // variant
    let add_parts = b.array_count(|b| b.token64())?;
    let _ = add_parts.len();
    let node_uid = b.u64()?;
    let scale = b.float3()?;
    b.token64()?; // material
    b.u32()?; // color
    b.f32()?; // terrainRot
    Ok((token, node_uid, scale))
}

fn decode_company_body(b: &mut Buf) -> Result<(String, String, u64, u64), String> {
    let (overlay_name, city_name, prefab_uid);
    if version_format() > 901 {
        city_name = b.token64()?;
        prefab_uid = b.u64()?;
        overlay_name = b.token64()?;
    } else {
        overlay_name = b.token64()?;
        city_name = b.token64()?;
        prefab_uid = b.u64()?;
    }
    let node_uid = b.u64()?;
    let spawn_points = b.array_count(|b| b.u64())?;
    if version_format() < 900 {
        for _ in 0..5 {
            b.array_count(|b| b.u64())?;
        }
    } else {
        for _ in 0..spawn_points.len() {
            b.u32()?; // flags
        }
    }
    Ok((overlay_name, city_name, prefab_uid, node_uid))
}

fn decode_service_body(b: &mut Buf) -> Result<(), String> {
    b.detail = Some(DetailBody::Service(FacilityDetail {
        node_uid: b.uid()?,
        prefab_uid: b.uid()?,
        child_item_uids: b.array_count(|b| b.uid())?,
    }));
    Ok(())
}

fn decode_cutplane_body(b: &mut Buf) -> Result<(), String> {
    b.array_count(|b| b.u64())?; // nodeUids
    Ok(())
}

fn decode_mover_body(b: &mut Buf) -> Result<(), String> {
    b.array_count(|b| b.token64())?; // tags
    b.token64()?; // model
    b.token64()?; // look
    b.token64()?; // variant
    b.f32()?; // speed
    b.f32()?; // endDelay
    b.f32()?; // width
    b.u32()?; // count
    b.array_count(|b| b.f32())?; // lengths
    b.array_count(|b| b.u64())?; // nodeUids
    Ok(())
}

fn decode_noweather_body(b: &mut Buf) -> Result<(), String> {
    let width = b.f32()?;
    let height = b.f32()?;
    let fog_mask_preset_id = b.i32()?;
    if version_format() > 900 {
        b.skip(16)?;
    }
    b.detail = Some(DetailBody::Tunnel(TunnelDetail {
        width,
        height,
        fog_mask_preset_id,
        node_uid: b.uid()?,
    }));
    Ok(())
}

fn decode_city_body(b: &mut Buf) -> Result<(String, f32, f32), String> {
    let token = b.token64()?;
    let width = b.f32()?;
    let height = b.f32()?;
    b.u64()?; // nodeUid
    Ok((token, width, height))
}

fn decode_hinge_body(b: &mut Buf) -> Result<(), String> {
    b.token64()?; // token
    b.token64()?; // look
    b.u64()?; // nodeUid
    b.f32()?; // minRot
    b.f32()?; // maxRot
    Ok(())
}

fn decode_map_overlay_body(b: &mut Buf) -> Result<(String, u64), String> {
    let name = b.token64()?;
    let node_uid = b.u64()?;
    Ok((name, node_uid))
}

fn decode_ferry_body(b: &mut Buf) -> Result<(String, u64, u64), String> {
    let ferry_port = b.token64()?;
    let prefab_uid = b.u64()?;
    let node_uid = b.u64()?;
    b.float3()?; // unloadOffset
    Ok((ferry_port, prefab_uid, node_uid))
}

fn decode_garage_body(b: &mut Buf) -> Result<(), String> {
    b.detail = Some(DetailBody::Garage(GarageDetail {
        city_name: b.token()?,
        garage_type: b.u32()?,
        node_uid: b.uid()?,
        prefab_uid: b.uid()?,
        child_item_uids: b.array_count(|b| b.uid())?,
    }));
    Ok(())
}

fn decode_camera_point_body(b: &mut Buf) -> Result<(), String> {
    b.array_count(|b| b.token64())?; // tags
    b.u64()?; // nodeUid
    Ok(())
}

fn decode_trigger_body(b: &mut Buf) -> Result<(Vec<(String, Vec<String>)>, Vec<u64>), String> {
    b.array_count(|b| b.token64())?; // tags
    let node_uids = b.array_count(|b| b.u64())?;
    let actions = b.array_count(|b| {
        let action = b.token64()?;
        let has_override = b.i32()?;
        for _ in 0..has_override.max(0) {
            b.u32()?;
        }
        let params = if has_override >= 0 {
            let params = b.array_count(|b| b.uint64_string())?;
            b.array_count(|b| b.u64())?; // targetTags
            b.f32()?; // range
            b.u32()?; // type
            params
        } else {
            Vec::new()
        };
        Ok((action, params))
    })?;
    if node_uids.len() == 1 {
        b.f32()?; // radius
    }
    Ok((actions, node_uids))
}

fn decode_fuel_pump_body(b: &mut Buf) -> Result<(), String> {
    b.detail = Some(DetailBody::FuelPump(FacilityDetail {
        node_uid: b.uid()?,
        prefab_uid: b.uid()?,
        child_item_uids: b.array_count(|b| b.uid())?,
    }));
    Ok(())
}

fn decode_sign_body(b: &mut Buf) -> Result<(String, u64, Vec<String>), String> {
    let token = b.token()?;
    let node_uid = b.u64()?;
    let look = b.token()?;
    let variant = b.token()?;
    let boards_count = b.u8()?;
    let mut boards = Vec::with_capacity(boards_count as usize);
    for _ in 0..boards_count {
        boards.push([b.token()?, b.token()?, b.token()?]);
    }
    let override_template = b.uint64_string()?;
    let mut text_items: Vec<String> = Vec::new();
    let mut override_boards = Vec::new();
    let mut items = Vec::new();
    if !override_template.is_empty() {
        if version_format() >= 906 {
            override_boards = b.array_count(|b| {
                let area_name = b.token()?;
                let flags = b.u8()?;
                let offset = if (flags & 0x01) != 0 {
                    Some([b.i8()?, b.i8()?])
                } else {
                    None
                };
                let template = if (flags & 0x02) != 0 {
                    Some(b.token()?)
                } else {
                    None
                };
                Ok(SignBoardOverride {
                    area_name,
                    flags,
                    offset,
                    template,
                })
            })?;
        }
        items = b.array_count(|b| {
            let id = b.u32()?;
            let area_name = b.token()?;
            let attributes = b.array_count(|b| {
                let value_type = b.u16()?;
                let index = b.u32()?;
                let value = match value_type {
                    1 => SignAttributeValue::I8(b.i8()?),
                    2 => SignAttributeValue::I32(b.i32()?),
                    3 => SignAttributeValue::U32(b.u32()?),
                    4 => SignAttributeValue::F32(b.f32()?),
                    5 => {
                        let text = b.uint64_string()?;
                        if !text.is_empty() {
                            text_items.push(text.clone());
                        }
                        SignAttributeValue::Text(text)
                    }
                    6 => SignAttributeValue::Uid(b.uid()?),
                    _ => SignAttributeValue::None,
                };
                Ok(SignAttribute(value_type, index, value))
            })?;
            Ok(SignTemplateItem {
                id,
                area_name,
                attributes,
            })
        })?;
    }
    b.detail = Some(DetailBody::Sign(SignDetail {
        token,
        node_uid: Uid(node_uid),
        look,
        variant,
        boards,
        override_template,
        override_boards,
        items,
    }));
    Ok((token_to_string(token.0), node_uid, text_items))
}

fn decode_bus_stop_body(b: &mut Buf) -> Result<(), String> {
    b.detail = Some(DetailBody::BusStop(BusStopDetail {
        city_name: b.token()?,
        prefab_uid: b.uid()?,
        node_uid: b.uid()?,
    }));
    Ok(())
}

fn decode_traffic_rule_body(b: &mut Buf) -> Result<(), String> {
    b.detail = Some(DetailBody::TrafficRule(TrafficRuleDetail {
        tags: b.array_count(|b| b.token())?,
        node_uids: b.array_count(|b| b.uid())?,
        rule_id: b.token()?,
        range: b.f32()?,
    }));
    Ok(())
}

fn decode_bezier_patch_body(b: &mut Buf) -> Result<(), String> {
    for _ in 0..16 {
        b.float3()?;
    }
    b.u16()?; // xTess
    b.u16()?; // zTess
    b.u64()?; // nodeUid
    b.u32()?; // randomSeed
    for _ in 0..3 {
        b.token64()?;
        b.u16()?;
        b.u8()?;
    }
    decode_vegetation_spheres(b)?;
    decode_quad_info(b)?;
    Ok(())
}

fn decode_trajectory_body(b: &mut Buf) -> Result<(Vec<u64>, Vec<(String, String)>), String> {
    let node_uids = b.array_count(|b| b.u64())?;
    if version_format() >= 895 {
        b.u64()?; // flags2
    } else {
        b.u32()?; // flags1
        b.token64()?; // accessRule
    }
    let route_rules = b.array_count(|b| {
        b.u32()?; // node
        b.token64()?; // rule
        b.u32()?; // padding
        b.float3()?; // params
        Ok(())
    })?;
    let _ = route_rules.len();
    let checkpoints = b.array_count(|b| {
        let route = b.token64()?;
        let checkpoint = b.token64()?;
        Ok((route, checkpoint))
    })?;
    if version_format() >= 895 {
        b.array_count(|b| b.token64())?; // tags
    } else {
        b.u32()?; // padding2
    }
    Ok((node_uids, checkpoints))
}

fn decode_map_area_body(b: &mut Buf) -> Result<(Vec<u64>, u32), String> {
    let node_uids = b.array_count(|b| b.u64())?;
    let color_index = b.u32()?;
    Ok((node_uids, color_index))
}

fn decode_far_model_body(b: &mut Buf) -> Result<(), String> {
    b.f32()?; // width
    b.f32()?; // height
    b.array_count(|b| {
        b.token64()?;
        b.float3()
    })?; // models
    b.array_count(|b| b.u64())?; // childUids
    b.array_count(|b| b.u64())?; // nodeUids
    Ok(())
}

fn decode_curve_body(b: &mut Buf) -> Result<(u64, u64, Vec<(String, String, usize)>), String> {
    if version_format() < 907 {
        return decode_single_curve_body(b);
    }
    let start_node_uid = b.u64()?;
    let end_node_uid = b.u64()?;
    b.u64()?; // paddingUid
    b.u64()?; // paddingUid
    b.f32()?; // length
    let subcurve_use_mask = b.u32()?;
    let subcurve_count = subcurve_use_mask.count_ones() as usize;
    let mut subcurves = Vec::with_capacity(subcurve_count);
    for _ in 0..subcurve_count {
        let model = b.token64()?;
        b.u32()?; // flags
        b.u32()?; // randomSeed
        b.f32()?; // stretchCoef
        b.f32()?; // scale
        b.f32()?; // fixedStep
        b.token64()?; // material
        b.u32()?; // color
        b.f32()?; // terrainRot
        b.token64()?; // firstPart
        b.token64()?; // lastPart
        b.token64()?; // centerPartVariation
        let model_look = b.token64()?;
        let height_offsets = b.array_count(|b| b.f32())?;
        b.f32()?; // initialHeightOffset
        b.f32()?; // offsetFromBaseCurveStartX
        b.f32()?; // offsetFromBaseCurveStartY
        b.f32()?; // offsetFromBaseCurveEndX
        b.f32()?; // offsetFromBaseCurveEndY
        subcurves.push((model, model_look, height_offsets.len()));
    }
    Ok((start_node_uid, end_node_uid, subcurves))
}

fn decode_single_curve_body(
    b: &mut Buf,
) -> Result<(u64, u64, Vec<(String, String, usize)>), String> {
    let model = b.token64()?;
    let start_node_uid = b.u64()?;
    let end_node_uid = b.u64()?;
    b.u64()?; // locatorNodeUid
    b.u64()?; // locatorNodeUid
    b.f32()?; // length
    b.u32()?; // randomSeed
    b.f32()?; // stretchCoef
    b.f32()?; // scale
    b.f32()?; // fixedStep
    b.token64()?; // material
    b.u32()?; // color
    b.f32()?; // terrainRot
    b.token64()?; // firstPart
    b.token64()?; // lastPart
    b.token64()?; // centerPartVariation
    let model_look = b.token64()?;
    let height_offsets = b.array_count(|b| b.f32())?;
    Ok((
        start_node_uid,
        end_node_uid,
        vec![(model, model_look, height_offsets.len())],
    ))
}

fn decode_walker_body(b: &mut Buf) -> Result<(), String> {
    b.token64()?; // namePrefix
    b.f32()?; // speed
    b.f32()?; // endDelay
    b.u32()?; // count
    b.f32()?; // width
    b.f32()?; // angle
    b.array_count(|b| b.f32())?; // lengths
    b.array_count(|b| b.u64())?; // nodeUids
    Ok(())
}

fn decode_camera_path_body(b: &mut Buf) -> Result<(), String> {
    b.array_count(|b| b.token64())?; // tags
    b.array_count(|b| b.u64())?; // nodeUids
    b.array_count(|b| b.u64())?; // trackPointNodeUids
    b.array_count(|b| b.u64())?; // curveControlNodeUids
    b.array_count(|b| {
        b.i32()?;
        b.i32()?;
        b.f32()?;
        b.f32()?;
        b.float3()?;
        b.float3()?;
        Ok(())
    })?; // keyFrames
    b.f32()?; // speed
    Ok(())
}

fn decode_cutscene_body(b: &mut Buf) -> Result<(u64, Vec<String>, Vec<String>), String> {
    let tags = b.array_count(|b| b.token64())?;
    let node_uid = b.u64()?;
    let actions = b.array_count(|b| {
        let params = b.array_count(|b| b.u32())?;
        let _ = params.len();
        let string_params = b.array_count(|b| b.uint64_string())?;
        b.array_count(|b| b.u64())?; // targetTags
        b.f32()?; // range
        b.u32()?; // actionFlags
        Ok(string_params)
    })?;
    let action_string_params: Vec<String> = actions.into_iter().flatten().collect();
    Ok((node_uid, tags, action_string_params))
}

fn decode_hookup_body(b: &mut Buf) -> Result<(), String> {
    b.uint64_string()?; // name
    b.u64()?; // nodeUid
    Ok(())
}

fn decode_visibility_area_body(b: &mut Buf) -> Result<(), String> {
    b.u64()?; // nodeUid
    b.f32()?; // width
    b.f32()?; // height
    b.array_count(|b| b.u64())?; // childItemUids
    Ok(())
}

fn decode_gate_body(b: &mut Buf) -> Result<(), String> {
    let model = b.token()?;
    let node_uids = b.array_count(|b| b.uid())?;
    for _ in 0..2 {
        b.uint64_string()?; // triggerUnitName
        b.i32()?; // triggerNodeIndex
    }
    b.detail = Some(DetailBody::Gate(GateDetail { model, node_uids }));
    Ok(())
}

fn decode_compound_body(b: &mut Buf) -> Result<(Vec<RawItem>, Vec<RawNode>), String> {
    b.u64()?; // nodeUid
    let child_items = b.array_count(|b| decode_simple_item(b))?;
    let child_nodes = b.array_count(|b| decode_raw_node(b))?;
    Ok((child_items, child_nodes))
}

fn decode_raw_node(b: &mut Buf) -> Result<RawNode, String> {
    let uid = b.u64()?;
    let pos = [b.i32()?, b.i32()?, b.i32()?];
    let rot = b.float4()?;
    let backward_item_uid = b.u64()?;
    let forward_item_uid = b.u64()?;
    b.u8()?; // flags
    let forward_country_id = b.u8()?;
    let backward_country_id = b.u8()?;
    b.u8()?; // flags2
    Ok(RawNode {
        uid,
        pos,
        rot,
        backward_item_uid,
        forward_item_uid,
        forward_country_id,
        backward_country_id,
    })
}

fn decode_simple_item(b: &mut Buf) -> Result<RawItem, String> {
    let version = b.u32()?;
    let uid = b.u64()?;
    let kdop_min = [b.f32()?, b.f32()?, b.f32()?, b.f32()?, b.f32()?];
    let kdop_max = [b.f32()?, b.f32()?, b.f32()?, b.f32()?, b.f32()?];
    let flags = b.u32()?;
    b.u8()?; // viewDistance
    let body_start = b.pos;
    let body = decode_body(version, b)?;
    if let Some(probes) = &mut b.surface_probe {
        if matches!(version, 1 | 3 | 4 | 39) {
            let patch = if version == 39 {
                Some(read_patch_probe(&b.data[body_start..b.pos])?)
            } else {
                None
            };
            let terrain = if version == 1 {
                let mut grids = Vec::with_capacity(2);
                let mut body = Buf::new(&b.data[body_start..b.pos]);
                let (start, end, _) = decode_terrain_body(&mut body, Some(&mut grids))?;
                Some(TerrainProbe {
                    start_node_uid: format!("{start:x}"),
                    end_node_uid: format!("{end:x}"),
                    origin: None,
                    grids,
                })
            } else {
                None
            };
            probes.push(SurfaceProbe {
                item_type: version,
                uid: format!("{uid:x}"),
                bounds: [kdop_min[0], kdop_min[2], kdop_max[0], kdop_max[2]],
                patch,
                terrain,
            });
        }
    }
    let item = RawItem {
        uid,
        kdop_min,
        kdop_max,
        flags,
        body,
    };
    if let Some(body) = b.detail.take() {
        let (x, y) = to_base_x_y(&item);
        b.details.push(DetailRecord {
            body,
            uid: Uid(uid),
            item_flags: flags,
            x,
            y,
            bounds: [kdop_min[0], kdop_min[2], kdop_max[0], kdop_max[2]],
            sector_x: 0,
            sector_y: 0,
        });
    }
    Ok(item)
}

#[derive(serde::Serialize)]
pub struct SurfaceProbe {
    item_type: u32,
    uid: String,
    bounds: [f32; 4],
    patch: Option<PatchProbe>,
    #[serde(skip_serializing_if = "Option::is_none")]
    terrain: Option<TerrainProbe>,
}

#[derive(serde::Serialize)]
struct TerrainProbe {
    start_node_uid: String,
    end_node_uid: String,
    origin: Option<[f64; 3]>,
    grids: Vec<GridProbe>,
}

#[derive(serde::Serialize)]
struct PatchProbe {
    control_points: [[f32; 3]; 16],
    node_uid: String,
    origin: Option<[f64; 3]>,
    #[serde(flatten)]
    surface: GridProbe,
}

#[derive(serde::Serialize)]
struct GridProbe {
    materials: Vec<String>,
    grid: [u16; 2],
    quads: Vec<u32>,
    offsets: Vec<(u16, u16, [f32; 3])>,
}

fn read_patch_probe(data: &[u8]) -> Result<PatchProbe, String> {
    let mut b = Buf::new(data);
    let mut control_points = [[0.0; 3]; 16];
    for point in &mut control_points {
        *point = b.float3()?;
    }
    b.u16()?;
    b.u16()?;
    let node_uid = format!("{:x}", b.u64()?);
    b.u32()?;
    for _ in 0..3 {
        b.token64()?;
        b.u16()?;
        b.u8()?;
    }
    decode_vegetation_spheres(&mut b)?;
    let surface = read_grid_probe(&mut b)?;
    Ok(PatchProbe {
        control_points,
        node_uid,
        origin: None,
        surface,
    })
}

fn read_grid_probe(b: &mut Buf) -> Result<GridProbe, String> {
    let material_count = b.u16()?;
    let mut materials = Vec::with_capacity(material_count.into());
    for _ in 0..material_count {
        materials.push(b.token64()?);
        b.u16()?;
    }
    let color_count = b.u16()?;
    b.skip(usize::from(color_count) * 4)?;
    let grid = [b.u16()?, b.u16()?];
    let quads = b.array_count(|b| b.u32())?;
    let offsets = b.array_count(|b| Ok((b.u16()?, b.u16()?, b.float3()?)))?;
    let normals = b.u32()? as usize;
    b.skip(
        normals
            .checked_mul(16)
            .ok_or("normal data length overflow")?,
    )?;
    Ok(GridProbe {
        materials,
        grid,
        quads,
        offsets,
    })
}

pub fn probe_surfaces(data: &[u8]) -> Result<Vec<SurfaceProbe>, String> {
    let mut b = Buf::new(data);
    let version = b.u32()?;
    if version > SUPPORTED_SECTOR_VERSION {
        return Err(format!("unsupported sector version {version}"));
    }
    set_version_format(version);
    b.pos = 0;
    b.surface_probe = Some(Vec::new());
    let (items, nodes) = decode_sector_struct(&mut b)?;
    if b.pos != data.len() {
        return Err(format!("decoded {} of {} bytes", b.pos, data.len()));
    }
    let mut origins = rustc_hash::FxHashMap::default();
    let mut pending: Vec<_> = items.iter().collect();
    let mut register = |node: &RawNode| {
        origins.insert(
            format!("{:x}", node.uid),
            node.pos.map(|v| f64::from(v) / 256.0),
        );
    };
    nodes.iter().for_each(&mut register);
    while let Some(item) = pending.pop() {
        if let RawBody::Compound {
            child_items,
            child_nodes,
        } = &item.body
        {
            child_nodes.iter().for_each(&mut register);
            pending.extend(child_items);
        }
    }
    let mut probes = b.surface_probe.take().unwrap_or_default();
    for probe in &mut probes {
        if let Some(patch) = &mut probe.patch {
            patch.origin = origins.get(&patch.node_uid).copied();
        }
        if let Some(terrain) = &mut probe.terrain {
            terrain.origin = origins.get(&terrain.start_node_uid).copied();
        }
    }
    Ok(probes)
}

fn decode_body(version: u32, b: &mut Buf) -> Result<RawBody, String> {
    Ok(match version {
        1 => {
            let (start_node_uid, end_node_uid, length) = decode_terrain_body(b, None)?;
            RawBody::Terrain {
                start_node_uid,
                end_node_uid,
                length,
            }
        }
        2 => {
            let (scheme, start_node_uid, end_node_uid) = decode_building_body(b)?;
            RawBody::Building {
                scheme,
                start_node_uid,
                end_node_uid,
            }
        }
        3 => {
            let (
                dlc_guard,
                road_look,
                start_node_uid,
                end_node_uid,
                length,
                railings,
                has_any_railing,
            ) = decode_road_body(b)?;
            RawBody::Road {
                dlc_guard,
                road_look,
                start_node_uid,
                end_node_uid,
                length,
                railings,
                has_any_railing,
            }
        }
        4 => {
            let (model, node_uids, origin_index) = decode_prefab_body(b)?;
            RawBody::Prefab {
                model,
                node_uids,
                origin_index,
            }
        }
        5 => {
            let (token, node_uid, scale) = decode_model_body(b)?;
            RawBody::Model {
                token,
                node_uid,
                scale,
            }
        }
        6 => {
            let (overlay_name, city_name, prefab_uid, node_uid) = decode_company_body(b)?;
            RawBody::Company {
                overlay_name,
                city_name,
                prefab_uid,
                node_uid,
            }
        }
        7 => {
            decode_service_body(b)?;
            RawBody::Other
        }
        8 => {
            decode_cutplane_body(b)?;
            RawBody::Other
        }
        9 => {
            decode_mover_body(b)?;
            RawBody::Other
        }
        11 => {
            decode_noweather_body(b)?;
            RawBody::Other
        }
        12 => {
            let (token, width, height) = decode_city_body(b)?;
            RawBody::City {
                token,
                width,
                height,
            }
        }
        13 => {
            decode_hinge_body(b)?;
            RawBody::Other
        }
        18 => {
            let (name, node_uid) = decode_map_overlay_body(b)?;
            RawBody::MapOverlay { name, node_uid }
        }
        19 => {
            let (ferry_port, prefab_uid, node_uid) = decode_ferry_body(b)?;
            RawBody::Ferry {
                ferry_port,
                prefab_uid,
                node_uid,
            }
        }
        21 => {
            // Sound: no variant fields in the TS struct definition
            RawBody::Other
        }
        22 => {
            decode_garage_body(b)?;
            RawBody::Other
        }
        23 => {
            decode_camera_point_body(b)?;
            RawBody::Other
        }
        28 => {
            decode_walker_body(b)?;
            RawBody::Other
        }
        34 => {
            let (actions, node_uids) = decode_trigger_body(b)?;
            RawBody::Trigger { actions, node_uids }
        }
        35 => {
            decode_fuel_pump_body(b)?;
            RawBody::Other
        }
        36 => {
            let (token, node_uid, text_items) = decode_sign_body(b)?;
            RawBody::Sign {
                token,
                node_uid,
                text_items,
            }
        }
        37 => {
            decode_bus_stop_body(b)?;
            RawBody::Other
        }
        38 => {
            decode_traffic_rule_body(b)?;
            RawBody::Other
        }
        39 => {
            decode_bezier_patch_body(b)?;
            RawBody::Other
        }
        40 => {
            let (child_items, child_nodes) = decode_compound_body(b)?;
            RawBody::Compound {
                child_items,
                child_nodes,
            }
        }
        41 => {
            let (node_uids, checkpoints) = decode_trajectory_body(b)?;
            RawBody::TrajectoryItem {
                node_uids,
                checkpoints,
            }
        }
        42 => {
            let (node_uids, color_index) = decode_map_area_body(b)?;
            RawBody::MapArea {
                node_uids,
                color_index,
            }
        }
        43 => {
            decode_far_model_body(b)?;
            RawBody::Other
        }
        44 => {
            let (start_node_uid, end_node_uid, subcurves) = decode_curve_body(b)?;
            RawBody::Curve {
                start_node_uid,
                end_node_uid,
                subcurves,
            }
        }
        45 => {
            decode_camera_path_body(b)?;
            RawBody::Other
        }
        46 => {
            let (node_uid, tags, action_string_params) = decode_cutscene_body(b)?;
            RawBody::Cutscene {
                node_uid,
                tags,
                action_string_params,
            }
        }
        47 => {
            decode_hookup_body(b)?;
            RawBody::Other
        }
        48 => {
            decode_visibility_area_body(b)?;
            RawBody::Other
        }
        49 => {
            decode_gate_body(b)?;
            RawBody::Other
        }
        _ => {
            return Err(format!("unknown item type {}", version));
        }
    })
}

// Matches `normalizeRadians` in truckermudgeon/maps, which returns (-PI, PI].
fn normalize_radians(theta: f64) -> f64 {
    let two_pi = PI * 2.0;
    let mut normalized = theta % two_pi;
    normalized = (normalized + two_pi) % two_pi;
    if normalized <= PI {
        normalized
    } else {
        normalized - two_pi
    }
}

fn to_base_x_y(i: &RawItem) -> (f64, f64) {
    (
        (i.kdop_min[0] as f64 + i.kdop_max[0] as f64) / 2.0,
        (i.kdop_min[2] as f64 + i.kdop_max[2] as f64) / 2.0,
    )
}

fn to_item(raw: &RawItem) -> Option<Item> {
    let (x, y) = to_base_x_y(raw);
    match &raw.body {
        RawBody::Terrain {
            start_node_uid,
            end_node_uid,
            length,
        } => Some(Item::Terrain(Terrain {
            uid: Uid(raw.uid),
            r#type: 1,
            x,
            y,
            start_node_uid: Uid(*start_node_uid),
            end_node_uid: Uid(*end_node_uid),
            length: *length,
            sector_x: 0,
            sector_y: 0,
        })),
        RawBody::Building {
            scheme,
            start_node_uid,
            end_node_uid,
        } => {
            if scheme != "scheme20" {
                return None;
            }
            Some(Item::Building(Building {
                uid: Uid(raw.uid),
                r#type: 2,
                x,
                y,
                scheme: scheme.clone(),
                start_node_uid: Uid(*start_node_uid),
                end_node_uid: Uid(*end_node_uid),
                sector_x: 0,
                sector_y: 0,
            }))
        }
        RawBody::Road {
            dlc_guard,
            road_look,
            start_node_uid,
            end_node_uid,
            length,
            railings,
            has_any_railing,
        } => Some(Item::Road(Road {
            uid: Uid(raw.uid),
            r#type: 3,
            x,
            y,
            dlc_guard: *dlc_guard,
            hidden: if (raw.flags & 0x02_00_00_00) != 0 {
                Some(true)
            } else {
                None
            },
            secret: if (raw.flags & 0x00_01_00_00) != 0 {
                Some(true)
            } else {
                None
            },
            road_look_token: road_look.clone(),
            start_node_uid: Uid(*start_node_uid),
            end_node_uid: Uid(*end_node_uid),
            railings: if *has_any_railing {
                railings.to_vec()
            } else {
                Vec::new()
            },
            length: *length as f64,
            sector_x: 0,
            sector_y: 0,
            maybe_divided: None,
        })),
        RawBody::Prefab {
            model,
            node_uids,
            origin_index,
        } => Some(Item::Prefab(Prefab {
            uid: Uid(raw.uid),
            r#type: 4,
            x,
            y,
            dlc_guard: (raw.flags & 0x00_00_ff_00) >> 8,
            token: model.clone(),
            hidden: if (raw.flags & 0x00_02_00_00) != 0 {
                Some(true)
            } else {
                None
            },
            secret: if (raw.flags & 0x00_00_00_20) != 0 {
                Some(true)
            } else {
                None
            },
            node_uids: node_uids.iter().map(|u| Uid(*u)).collect(),
            origin_node_index: *origin_index,
            sector_x: 0,
            sector_y: 0,
        })),
        RawBody::Model {
            token,
            node_uid,
            scale,
        } => Some(Item::Model(Model {
            uid: Uid(raw.uid),
            r#type: 5,
            x,
            y,
            token: token.clone(),
            node_uid: Uid(*node_uid),
            scale: Scale {
                x: scale[0],
                y: scale[2],
                z: scale[1],
            },
            sector_x: 0,
            sector_y: 0,
        })),
        RawBody::Company {
            overlay_name,
            city_name,
            prefab_uid,
            node_uid,
        } => Some(Item::Company(CompanyItem {
            uid: Uid(raw.uid),
            r#type: 6,
            x,
            y,
            token: overlay_name.clone(),
            city_token: city_name.clone(),
            prefab_uid: Uid(*prefab_uid),
            node_uid: Uid(*node_uid),
            sector_x: 0,
            sector_y: 0,
        })),
        RawBody::MapOverlay { name, node_uid } => Some(Item::MapOverlay(MapOverlayInternal {
            uid: Uid(raw.uid),
            x,
            y,
            dlc_guard: (raw.flags & 0x00_00_ff_00) >> 8,
            overlay_type: raw.flags & 0x0f,
            token: name.clone(),
            node_uid: Uid(*node_uid),
            sector_x: 0,
            sector_y: 0,
        })),
        RawBody::Ferry {
            ferry_port,
            prefab_uid,
            node_uid,
        } => Some(Item::Ferry(FerryItem {
            uid: Uid(raw.uid),
            r#type: 19,
            x,
            y,
            token: ferry_port.clone(),
            train: (raw.flags & 0x01) != 0,
            prefab_uid: Uid(*prefab_uid),
            node_uid: Uid(*node_uid),
            sector_x: 0,
            sector_y: 0,
        })),
        RawBody::City {
            token,
            width,
            height,
        } => Some(Item::City(CityArea {
            uid: Uid(raw.uid),
            r#type: 12,
            x,
            y,
            token: token.clone(),
            hidden: (raw.flags & 0x01) != 0,
            width: *width,
            height: *height,
            sector_x: 0,
            sector_y: 0,
        })),
        RawBody::Trigger { actions, node_uids } => Some(Item::Trigger(Trigger {
            uid: Uid(raw.uid),
            r#type: 34,
            x,
            y,
            dlc_guard: (raw.flags & 0x00_00_ff_00) >> 8,
            actions: actions.clone(),
            node_uids: node_uids.iter().map(|u| Uid(*u)).collect(),
            sector_x: 0,
            sector_y: 0,
        })),
        RawBody::Sign {
            token,
            node_uid,
            text_items,
        } => Some(Item::Sign(Sign {
            uid: Uid(raw.uid),
            r#type: 36,
            x,
            y,
            token: token.clone(),
            node_uid: Uid(*node_uid),
            text_items: text_items.clone(),
            sector_x: 0,
            sector_y: 0,
        })),
        RawBody::Curve {
            start_node_uid,
            end_node_uid,
            subcurves,
        } => {
            let none_a = subcurves.iter().all(|(m, _, _)| m != CENTER_KERB_A);
            let none_b = subcurves.iter().all(|(m, _, _)| m != CENTER_KERB_B);
            if none_a && none_b {
                return None;
            }
            Some(Item::Curve(Curve {
                uid: Uid(raw.uid),
                r#type: 44,
                x,
                y,
                subcurves: subcurves
                    .iter()
                    .map(|(model, look, num_buildings)| CurveSubcurve {
                        model: model.clone(),
                        look: look.clone(),
                        num_buildings: *num_buildings,
                    })
                    .collect(),
                start_node_uid: Uid(*start_node_uid),
                end_node_uid: Uid(*end_node_uid),
                sector_x: 0,
                sector_y: 0,
            }))
        }
        RawBody::TrajectoryItem {
            node_uids,
            checkpoints,
        } => {
            if !checkpoints.iter().any(|(_, c)| c == "offer_point") {
                return None;
            }
            Some(Item::TrajectoryItem(TrajectoryItem {
                uid: Uid(raw.uid),
                r#type: 41,
                x,
                y,
                node_uids: node_uids.iter().map(|u| Uid(*u)).collect(),
                checkpoints: checkpoints
                    .iter()
                    .map(|(route, checkpoint)| Checkpoint {
                        route: route.clone(),
                        checkpoint: checkpoint.clone(),
                    })
                    .collect(),
                sector_x: 0,
                sector_y: 0,
            }))
        }
        RawBody::MapArea {
            node_uids,
            color_index,
        } => Some(Item::MapArea(MapArea {
            uid: Uid(raw.uid),
            r#type: 42,
            x,
            y,
            dlc_guard: (raw.flags & 0x00_00_ff_00) >> 8,
            draw_over: if (raw.flags & 0x00_00_00_01) != 0 {
                Some(true)
            } else {
                None
            },
            node_uids: node_uids.iter().map(|u| Uid(*u)).collect(),
            color: *color_index,
            sector_x: 0,
            sector_y: 0,
        })),
        RawBody::Cutscene {
            node_uid,
            tags,
            action_string_params,
        } => Some(Item::Cutscene(Cutscene {
            uid: Uid(raw.uid),
            r#type: 46,
            x,
            y,
            dlc_guard: (raw.flags & 0x00_00_ff_00) >> 8,
            flags: raw.flags,
            tags: tags.clone(),
            node_uid: Uid(*node_uid),
            action_string_params: action_string_params.clone(),
            sector_x: 0,
            sector_y: 0,
        })),
        RawBody::Compound { .. } | RawBody::Other => None,
    }
}

fn to_node(raw: &RawNode) -> Node {
    let [qw, _qx, qy, _qz] = raw.rot;
    let rotation = normalize_radians((-qy as f64).atan2(qw as f64) * 2.0 - PI / 2.0);
    Node {
        uid: Uid(raw.uid),
        x: raw.pos[0] as f64 / 256.0,
        y: raw.pos[2] as f64 / 256.0,
        z: raw.pos[1] as f64 / 256.0,
        rotation,
        rotation_quat: raw.rot,
        forward_item_uid: Uid(raw.forward_item_uid),
        backward_item_uid: Uid(raw.backward_item_uid),
        forward_country_id: raw.forward_country_id,
        backward_country_id: raw.backward_country_id,
        sector_x: 0,
        sector_y: 0,
    }
}

fn decode_sector_struct(b: &mut Buf) -> Result<(Vec<RawItem>, Vec<RawNode>), String> {
    let version = b.u32()?;
    if version < 903 {
        eprintln!("warning: older .base file version {}", version);
    }
    b.token64()?; // gameId
    b.u32()?; // padding
    let items = b.array_count(|b| decode_simple_item(b))?;
    let nodes = b.array_count(|b| decode_raw_node(b))?;
    b.array_count(|b| b.u64())?; // visibleAreaChildUids
    Ok((items, nodes))
}

/// Highest sector (`.base`) format version this parser understands.
///
/// Sector format history: 901 (1.51) -> 903 (1.55) -> 905 (1.57) -> 906 (1.58)
/// -> 907 (1.59-1.62). 1.61 changed the `.desc` descriptor format to version 3
/// *without* bumping this number, but this parser never reads `.desc` files, so
/// that change is irrelevant here. Source of truth for new numbers:
/// https://github.com/sk-zk/map-docs/wiki/Map-format-version
pub const SUPPORTED_SECTOR_VERSION: u32 = 907;

/// Newest sector version seen in this run (0 = none seen yet).
pub static NEWEST_SECTOR_VERSION: AtomicU32 = AtomicU32::new(0);
/// Number of sectors skipped because they were newer than SUPPORTED_SECTOR_VERSION.
pub static SKIPPED_NEWER_SECTORS: AtomicUsize = AtomicUsize::new(0);
/// The newest unsupported version seen (for the error message).
pub static NEWEST_UNSUPPORTED_VERSION: AtomicU32 = AtomicU32::new(0);

pub fn parse_sector(buffer: &[u8]) -> Result<Option<SectorItems>, String> {
    if buffer.len() < 100 {
        return Ok(None);
    }
    let version = u32::from_le_bytes(buffer[0..4].try_into().unwrap());

    // Record the version for the end-of-run report. Never silently accept a
    // newer format: doing so used to drop sectors without any error, which
    // produces a plausible-looking but truncated map. `main` aborts if
    // SKIPPED_NEWER_SECTORS is non-zero.
    NEWEST_SECTOR_VERSION.fetch_max(version, Ordering::Relaxed);
    if version > SUPPORTED_SECTOR_VERSION {
        SKIPPED_NEWER_SECTORS.fetch_add(1, Ordering::Relaxed);
        NEWEST_UNSUPPORTED_VERSION.fetch_max(version, Ordering::Relaxed);
        return Ok(None);
    }
    set_version_format(version);

    let mut b = Buf::new(buffer);
    let (raw_items, raw_nodes) = decode_sector_struct(&mut b)?;
    if b.pos != buffer.len() {
        return Err(format!(
            "not enough bytes read; expected {}, actual {}",
            buffer.len(),
            b.pos
        ));
    }

    let mut items: Vec<Item> = Vec::new();
    for ri in &raw_items {
        if let Some(i) = to_item(ri) {
            items.push(i);
        }
    }
    let mut nodes: Vec<Node> = raw_nodes.iter().map(to_node).collect();

    for ri in &raw_items {
        if let RawBody::Compound {
            child_items,
            child_nodes,
        } = &ri.body
        {
            let mut pushed = false;
            for ci in child_items {
                if let Some(i) = to_item(ci) {
                    match &i {
                        Item::Model(_) | Item::Building(_) | Item::Curve(_) => {
                            items.push(i);
                            pushed = true;
                        }
                        _ => {}
                    }
                }
            }
            if pushed {
                nodes.extend(child_nodes.iter().map(to_node));
            }
        }
    }

    // The first of several records with one uid is kept, and it has to be the last one decoded.
    let mut detail = b.details;
    detail.reverse();
    Ok(Some(SectorItems {
        items,
        nodes,
        detail,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    const MARKER: u32 = 0xfeed_beef;

    fn decode_then_marker(version: u32, item_type: u32, mut body: Vec<u8>) -> RawBody {
        body.extend(MARKER.to_le_bytes());
        set_version_format(version);
        let mut b = Buf::new(&body);
        let decoded = decode_body(item_type, &mut b).expect("body");
        assert_eq!(b.u32().expect("next item"), MARKER);
        decoded
    }

    fn words(count: usize) -> Vec<u8> {
        vec![0; count * 4]
    }

    #[test]
    fn walker_body_is_consumed() {
        let mut body = words(7);
        body.extend(1u32.to_le_bytes());
        body.extend(words(1));
        body.extend(2u32.to_le_bytes());
        body.extend(words(4));
        decode_then_marker(907, 28, body);
    }

    #[test]
    fn company_spawn_points_are_followed_by_their_flags_since_900() {
        let uids = |uids: &[u64]| {
            let mut array = (uids.len() as u32).to_le_bytes().to_vec();
            array.extend(uids.iter().flat_map(|uid| uid.to_le_bytes()));
            array
        };
        let flags = [0xf1u32, 0xf4].map(u32::to_le_bytes).concat();
        let point_groups = [
            uids(&[53]),
            uids(&[]),
            uids(&[54, 55]),
            uids(&[]),
            uids(&[56]),
        ];
        for (version, header, after_points) in [
            (898, [11, 12, 41, 42], point_groups.concat()),
            (900, [11, 12, 41, 42], flags.clone()),
            (901, [11, 12, 41, 42], flags.clone()),
            (903, [12, 41, 11, 42], flags.clone()),
            (905, [12, 41, 11, 42], flags.clone()),
            (906, [12, 41, 11, 42], flags.clone()),
            (907, [12, 41, 11, 42], flags.clone()),
        ] {
            let mut body = header.map(u64::to_le_bytes).concat();
            body.extend(uids(&[51, 52]));
            body.extend(after_points);
            let RawBody::Company {
                overlay_name,
                city_name,
                prefab_uid,
                node_uid,
            } = decode_then_marker(version, 6, body)
            else {
                panic!("expected a company");
            };
            assert_eq!((overlay_name.as_str(), city_name.as_str()), ("a", "b"));
            assert_eq!((prefab_uid, node_uid), (41, 42));
        }
    }

    #[test]
    fn curves_have_several_subcurves_since_907() {
        let mut inline_curve = words(2);
        inline_curve.extend([11u64, 22].map(u64::to_le_bytes).concat());
        inline_curve.extend(words(21));
        inline_curve.extend(2u32.to_le_bytes());
        inline_curve.extend(words(2));

        let mut two_subcurves = [11u64, 22, 0, 0].map(u64::to_le_bytes).concat();
        two_subcurves.extend(words(1));
        two_subcurves.extend(0b101u32.to_le_bytes());
        for height_offset_count in [2, 1] {
            two_subcurves.extend(words(19));
            two_subcurves.extend((height_offset_count as u32).to_le_bytes());
            two_subcurves.extend(words(height_offset_count + 5));
        }

        for (version, body, height_offset_counts) in [
            (901, inline_curve.clone(), &[2][..]),
            (903, inline_curve.clone(), &[2]),
            (906, inline_curve, &[2]),
            (907, two_subcurves, &[2, 1]),
        ] {
            let RawBody::Curve {
                start_node_uid,
                end_node_uid,
                subcurves,
            } = decode_then_marker(version, 44, body)
            else {
                panic!("expected a curve");
            };
            assert_eq!((start_node_uid, end_node_uid), (11, 22));
            let counts: Vec<usize> = subcurves.iter().map(|(_, _, count)| *count).collect();
            assert_eq!(counts, height_offset_counts);
        }
    }

    #[test]
    fn sign_board_overrides_start_at_906() {
        let sign = |board_overrides: &[u8]| {
            let mut body = words(2);
            body.extend(33u64.to_le_bytes());
            body.extend(words(4));
            body.push(0);
            body.extend(4u64.to_le_bytes());
            body.extend(b"tmpl");
            body.extend(board_overrides);
            body.extend(1u32.to_le_bytes());
            body.extend(words(3));
            body.extend(1u32.to_le_bytes());
            body.extend(5u16.to_le_bytes());
            body.extend(words(1));
            body.extend(4u64.to_le_bytes());
            body.extend(b"Riga");
            body
        };
        let one_board = [&1u32.to_le_bytes()[..], &[0; 9]].concat();
        for (version, body) in [
            (901, sign(&[])),
            (905, sign(&[])),
            (906, sign(&one_board)),
            (907, sign(&one_board)),
        ] {
            let RawBody::Sign {
                node_uid,
                text_items,
                ..
            } = decode_then_marker(version, 36, body)
            else {
                panic!("expected a sign");
            };
            assert_eq!(node_uid, 33);
            assert_eq!(text_items, ["Riga"]);
        }
    }

    #[test]
    fn detail_records_keep_their_json_layout() {
        let mut body = 11u64.to_le_bytes().to_vec(); // token "a"
        body.extend(0x2au64.to_le_bytes()); // node uid
        body.extend(words(4)); // look, variant
        body.push(1);
        body.extend([12u64, 0, 13].map(u64::to_le_bytes).concat());
        body.extend(1u64.to_le_bytes());
        body.push(b't');
        body.extend(2u32.to_le_bytes()); // board overrides
        body.extend(words(2));
        body.extend([3, 0xff, 2]); // flags, offset
        body.extend(14u64.to_le_bytes());
        body.extend(words(2));
        body.push(0);
        body.extend(1u32.to_le_bytes()); // items
        body.extend(5u32.to_le_bytes());
        body.extend(15u64.to_le_bytes());
        body.extend(6u32.to_le_bytes()); // attributes
        for (value_type, value) in [
            (0u16, vec![]),
            (1, vec![0xfe]),
            (2, (-3i32).to_le_bytes().to_vec()),
            (4, 1.5f32.to_le_bytes().to_vec()),
            (5, [&2u64.to_le_bytes()[..], b"hi"].concat()),
            (6, 0xabu64.to_le_bytes().to_vec()),
        ] {
            body.extend(value_type.to_le_bytes());
            body.extend(words(1));
            body.extend(value);
        }

        let mut item = 36u32.to_le_bytes().to_vec();
        item.extend(0xffu64.to_le_bytes());
        for bound in [1f32, 0.0, 2.0, 0.0, 0.0, 3.0, 0.0, 6.0, 0.0, 0.0] {
            item.extend(bound.to_le_bytes());
        }
        item.extend(9u32.to_le_bytes());
        item.push(0);
        item.extend(body);

        set_version_format(907);
        let mut b = Buf::new(&item);
        decode_simple_item(&mut b).expect("sign");
        assert_eq!(b.pos, item.len());
        assert_eq!(
            serde_json::to_string(&b.details).unwrap(),
            concat!(
                r#"[{"token":"a","nodeUid":"2a","look":"","variant":"","boards":[["b","","c"]],"#,
                r#""overrideTemplate":"t","overrideBoards":["#,
                r#"{"areaName":"","flags":3,"offset":[-1,2],"template":"d"},"#,
                r#"{"areaName":"","flags":0,"offset":null,"template":null}],"#,
                r#""items":[{"id":5,"areaName":"e","attributes":[[0,0,null],[1,0,-2],[2,0,-3],"#,
                r#"[4,0,1.5],[5,0,"hi"],[6,0,"ab"]]}],"#,
                r#""uid":"ff","itemFlags":9,"x":2.0,"y":4.0,"bounds":[1.0,2.0,3.0,6.0],"#,
                r#""sectorX":0,"sectorY":0}]"#
            )
        );
    }

    fn sector_with_items(version: u32, items: &[(u32, u64, Vec<u8>)]) -> Vec<u8> {
        let mut data = version.to_le_bytes().to_vec();
        data.extend(words(3)); // gameId, padding
        data.extend((items.len() as u32).to_le_bytes());
        for (item_type, uid, body) in items {
            data.extend(item_type.to_le_bytes());
            data.extend(uid.to_le_bytes());
            data.extend(words(11)); // bounds, flags
            data.push(0); // view distance
            data.extend(body);
        }
        data.extend(words(2)); // node count, visible area count
        data
    }

    #[test]
    fn last_decoded_detail_record_comes_first() {
        let bus_stop = |city: u64| [city, 0, 0].map(u64::to_le_bytes).concat();
        let data = sector_with_items(907, &[(37, 5, bus_stop(11)), (37, 5, bus_stop(12))]);
        let sector = parse_sector(&data).unwrap().unwrap();
        let cities: Vec<String> = sector
            .detail
            .iter()
            .map(|record| match &record.body {
                DetailBody::BusStop(stop) => token_to_string(stop.city_name.0),
                _ => panic!("expected a bus stop"),
            })
            .collect();
        assert_eq!(cities, ["b", "a"]);
    }

    #[test]
    fn sector_must_be_read_to_its_last_byte() {
        let mut data = sector_with_items(907, &[(28, 0, words(9))]);
        let sector = parse_sector(&data)
            .expect("valid sector")
            .expect("supported version");
        assert!(sector.items.is_empty());
        data.push(0);
        assert!(parse_sector(&data).is_err());
    }
}

thread_local! {
    static VERSION_FORMAT: std::cell::Cell<u32> = const { std::cell::Cell::new(903) };
}

fn version_format() -> u32 {
    VERSION_FORMAT.with(|v| v.get())
}

pub fn set_version_format(v: u32) {
    VERSION_FORMAT.with(|c| c.set(v))
}
