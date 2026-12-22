use crate::formats::token_to_string;
use byteorder::{LittleEndian, ReadBytesExt};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PpdNode {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub rotation: f32,
    #[serde(rename = "rotationDir")]
    pub rotation_dir: [f32; 3],
    #[serde(rename = "inputLanes")]
    pub input_lanes: Vec<i32>,
    #[serde(rename = "outputLanes")]
    pub output_lanes: Vec<i32>,
    /// All 8 input slots, `null` for an empty (-1) slot. The
    /// packed `inputLanes` shifts every index after a gap; this does not.
    #[serde(rename = "inputLaneSlots")]
    pub input_lane_slots: [Option<i32>; 8],
    #[serde(rename = "outputLaneSlots")]
    pub output_lane_slots: [Option<i32>; 8],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PpdSpawnPoint {
    pub r#type: u32,
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PpdMapPoint {
    Polygon {
        x: f32,
        y: f32,
        z: f32,
        neighbors: Vec<i32>,
        r#type: String, // "polygon"
        color: u32,
        #[serde(rename = "roadOver")]
        road_over: bool,
    },
    Road {
        x: f32,
        y: f32,
        z: f32,
        neighbors: Vec<i32>,
        r#type: String, // "road"
        #[serde(rename = "navFlags")]
        nav_flags: serde_json::Value,
        #[serde(rename = "navNode")]
        nav_node: serde_json::Value,
        #[serde(rename = "lanesLeft")]
        lanes_left: serde_json::Value,
        #[serde(rename = "lanesRight")]
        lanes_right: serde_json::Value,
        offset: u32,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PpdTriggerPoint {
    pub x: f32,
    pub y: f32,
    pub action: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NavCurvePos {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub rotation: f32,
    #[serde(rename = "rotationQuat")]
    pub rotation_quat: [f32; 4],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PpdNavCurve {
    #[serde(rename = "navNodeIndex")]
    pub nav_node_index: u32,
    pub start: NavCurvePos,
    pub end: NavCurvePos,
    #[serde(rename = "nextLines")]
    pub next_lines: Vec<i32>,
    #[serde(rename = "prevLines")]
    pub prev_lines: Vec<i32>,
    #[serde(rename = "semaphoreId")]
    pub semaphore_id: i32,
    pub token: String,
    pub flags: u32,
    #[serde(rename = "startNode")]
    pub start_node: u8,
    #[serde(rename = "startLane")]
    pub start_lane: u8,
    #[serde(rename = "endNode")]
    pub end_node: u8,
    #[serde(rename = "endLane")]
    pub end_lane: u8,
    pub length: f32,
    #[serde(rename = "trafficRule")]
    pub traffic_rule: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PpdNavNodeConnection {
    #[serde(rename = "targetNavNodeIndex")]
    pub target_nav_node_index: u16,
    #[serde(rename = "curveIndices")]
    pub curve_indices: Vec<u16>,
    /// The game's own connection length.
    pub length: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PpdNavNode {
    pub r#type: String,
    #[serde(rename = "endIndex")]
    pub end_index: u16,
    pub connections: Vec<PpdNavNodeConnection>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PpdSemaphore {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub rotation: f32,
    pub r#type: u32,
    pub id: u32,
    pub intervals: [f32; 4],
    pub cycle: f32,
    pub profile: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrefabDescription {
    pub nodes: Vec<PpdNode>,
    #[serde(rename = "spawnPoints")]
    pub spawn_points: Vec<PpdSpawnPoint>,
    #[serde(rename = "mapPoints")]
    pub map_points: Vec<PpdMapPoint>,
    #[serde(rename = "triggerPoints")]
    pub trigger_points: Vec<PpdTriggerPoint>,
    #[serde(rename = "navCurves")]
    pub nav_curves: Vec<PpdNavCurve>,
    #[serde(rename = "navNodes")]
    pub nav_nodes: serde_json::Value,
    pub semaphores: Vec<PpdSemaphore>,
}

fn normalize_radians(rad: f64) -> f64 {
    let mut a = rad % (2.0 * std::f64::consts::PI);
    if a < -std::f64::consts::PI {
        a += 2.0 * std::f64::consts::PI;
    } else if a > std::f64::consts::PI {
        a -= 2.0 * std::f64::consts::PI;
    }
    a
}

fn get_xyzr(pos: [f32; 3], rot_quat: [f32; 4]) -> NavCurvePos {
    let x = pos[0];
    let z = pos[1];
    let y = pos[2];
    let qw = rot_quat[0] as f64;
    let qy = rot_quat[2] as f64;
    let rotation =
        normalize_radians(f64::atan2(-qy, qw) * 2.0 - std::f64::consts::FRAC_PI_2) as f32;
    NavCurvePos {
        x,
        y,
        z,
        rotation,
        rotation_quat: rot_quat,
    }
}

pub fn parse_prefab_ppd(buffer: &[u8]) -> Result<PrefabDescription, String> {
    if buffer.len() < 4 {
        return Err("PPD buffer too short".to_string());
    }
    let mut cursor = buffer;
    let version = cursor
        .read_u32::<LittleEndian>()
        .map_err(|e| e.to_string())?;

    let num_nodes = cursor
        .read_u32::<LittleEndian>()
        .map_err(|e| e.to_string())? as usize;
    let num_nav_curves = cursor
        .read_u32::<LittleEndian>()
        .map_err(|e| e.to_string())? as usize;
    let _num_signs = cursor
        .read_u32::<LittleEndian>()
        .map_err(|e| e.to_string())? as usize;
    let num_semaphores = cursor
        .read_u32::<LittleEndian>()
        .map_err(|e| e.to_string())? as usize;
    let num_spawn_points = cursor
        .read_u32::<LittleEndian>()
        .map_err(|e| e.to_string())? as usize;
    let _num_terrain_points = cursor
        .read_u32::<LittleEndian>()
        .map_err(|e| e.to_string())? as usize;
    let _num_terrain_point_variants = cursor
        .read_u32::<LittleEndian>()
        .map_err(|e| e.to_string())? as usize;
    let num_map_points = cursor
        .read_u32::<LittleEndian>()
        .map_err(|e| e.to_string())? as usize;
    let num_trigger_points = cursor
        .read_u32::<LittleEndian>()
        .map_err(|e| e.to_string())? as usize;
    let _num_intersections = cursor
        .read_u32::<LittleEndian>()
        .map_err(|e| e.to_string())? as usize;

    let num_nav_nodes = if version >= 22 {
        cursor
            .read_u32::<LittleEndian>()
            .map_err(|e| e.to_string())? as usize
    } else {
        0
    };

    let read_ptr = |c: &mut &[u8]| -> Result<usize, String> {
        c.read_u32::<LittleEndian>()
            .map_err(|e| e.to_string())
            .map(|v| v as usize)
    };

    let nodes_ptr = read_ptr(&mut cursor)?;
    let nav_curves_ptr = read_ptr(&mut cursor)?;
    let _signs_ptr = read_ptr(&mut cursor)?;
    let semaphores_ptr = read_ptr(&mut cursor)?;
    let spawn_points_ptr = read_ptr(&mut cursor)?;
    let _terrain_positions_ptr = read_ptr(&mut cursor)?;
    let _terrain_normals_ptr = read_ptr(&mut cursor)?;
    let _terrain_variants_ptr = read_ptr(&mut cursor)?;
    let map_points_ptr = read_ptr(&mut cursor)?;
    let trigger_points_ptr = read_ptr(&mut cursor)?;
    let _intersections_ptr = read_ptr(&mut cursor)?;
    let nav_nodes_ptr = if version >= 22 {
        read_ptr(&mut cursor)?
    } else {
        0
    };

    // Parse nodes
    let mut nodes = Vec::with_capacity(num_nodes);
    if nodes_ptr > 0 && nodes_ptr < buffer.len() {
        let mut cur = &buffer[nodes_ptr..];
        for _ in 0..num_nodes {
            let _tp_idx = cur.read_u32::<LittleEndian>().map_err(|e| e.to_string())?;
            let _tp_cnt = cur.read_u32::<LittleEndian>().map_err(|e| e.to_string())?;
            let _v_idx = cur.read_u32::<LittleEndian>().map_err(|e| e.to_string())?;
            let _v_cnt = cur.read_u32::<LittleEndian>().map_err(|e| e.to_string())?;
            let px = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let py = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let pz = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let rx = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let ry = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let rz = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;

            let mut input_lanes = Vec::new();
            let mut input_lane_slots = [None; 8];
            for slot in input_lane_slots.iter_mut() {
                let l = cur.read_i32::<LittleEndian>().map_err(|e| e.to_string())?;
                if l != -1 {
                    input_lanes.push(l);
                    *slot = Some(l);
                }
            }
            let mut output_lanes = Vec::new();
            let mut output_lane_slots = [None; 8];
            for slot in output_lane_slots.iter_mut() {
                let l = cur.read_i32::<LittleEndian>().map_err(|e| e.to_string())?;
                if l != -1 {
                    output_lanes.push(l);
                    *slot = Some(l);
                }
            }

            let rotation = f32::atan2(rz, rx);
            nodes.push(PpdNode {
                x: px,
                y: pz,
                z: py,
                rotation,
                rotation_dir: [rx, ry, rz],
                input_lanes,
                output_lanes,
                input_lane_slots,
                output_lane_slots,
            });
        }
    }

    // Parse spawn points
    let mut spawn_points = Vec::with_capacity(num_spawn_points);
    if spawn_points_ptr > 0 && spawn_points_ptr < buffer.len() {
        let mut cur = &buffer[spawn_points_ptr..];
        for _ in 0..num_spawn_points {
            let px = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let _py = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let pz = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let _q0 = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let _q1 = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let _q2 = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let _q3 = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let sp_type = cur.read_u32::<LittleEndian>().map_err(|e| e.to_string())?;
            if version >= 24 {
                let _unk = cur.read_u32::<LittleEndian>().map_err(|e| e.to_string())?;
            }
            spawn_points.push(PpdSpawnPoint {
                r#type: sp_type,
                x: px,
                y: pz,
            });
        }
    }

    // Parse map points
    let skip_base_roads = num_map_points > num_nodes + 1;
    let mut map_points = Vec::with_capacity(num_map_points);
    if map_points_ptr > 0 && map_points_ptr < buffer.len() {
        let mut cur = &buffer[map_points_ptr..];
        for _ in 0..num_map_points {
            let _ext_val = cur.read_u8().map_err(|e| e.to_string())?;
            let size_and_offset = cur.read_u8().map_err(|e| e.to_string())?;
            let paint = cur.read_u8().map_err(|e| e.to_string())?;
            let _unk = cur.read_u8().map_err(|e| e.to_string())?;

            let nav_node_flags = cur.read_u8().map_err(|e| e.to_string())?;
            let nav_control_flags = cur.read_u8().map_err(|e| e.to_string())?;
            let _nav_unk = cur.read_u16::<LittleEndian>().map_err(|e| e.to_string())?;

            let px = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let py = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let pz = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;

            let mut neighbors = Vec::with_capacity(6);
            for _ in 0..6 {
                neighbors.push(cur.read_i32::<LittleEndian>().map_err(|e| e.to_string())?);
            }
            let neighbor_count =
                cur.read_u32::<LittleEndian>().map_err(|e| e.to_string())? as usize;
            neighbors.truncate(neighbor_count);

            let is_polygon = (size_and_offset & 0x0f) == 13;
            let is_base = (nav_control_flags & 0x02) != 0;

            if is_polygon {
                let light = (paint & 0x02) != 0;
                let dark = (paint & 0x04) != 0;
                let green = (paint & 0x08) != 0;
                let road_over = (paint & 0x01) != 0;
                let color = if light {
                    1
                } else if dark {
                    2
                } else if green {
                    3
                } else {
                    0
                };

                map_points.push(PpdMapPoint::Polygon {
                    x: px,
                    y: pz,
                    z: py,
                    neighbors,
                    r#type: "polygon".to_string(),
                    color,
                    road_over,
                });
            } else if !(skip_base_roads && is_base) {
                let road_size = size_and_offset & 0x0f;
                let road_offset = (size_and_offset & 0xf0) >> 4;
                let (lanes_left, lanes_right) = match road_size {
                    0 => (serde_json::json!(0), serde_json::json!(1)),
                    1 => (serde_json::json!(1), serde_json::json!(1)),
                    2 => (serde_json::json!(2), serde_json::json!(2)),
                    3 => (serde_json::json!(3), serde_json::json!(3)),
                    4 => (serde_json::json!(4), serde_json::json!(4)),
                    5 => (serde_json::json!(2), serde_json::json!(2)),
                    6 => (serde_json::json!(3), serde_json::json!(3)),
                    7 => (serde_json::json!(4), serde_json::json!(4)),
                    8 => (serde_json::json!(0), serde_json::json!(3)),
                    14 => (serde_json::json!("auto"), serde_json::json!("auto")),
                    _ => (serde_json::json!(0), serde_json::json!(1)),
                };
                let offset = match road_offset {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 5,
                    4 => 10,
                    5 => 15,
                    6 => 20,
                    7 => 25,
                    _ => 0,
                };
                let is_start = (nav_control_flags & 0x01) != 0;
                let is_exit = (nav_control_flags & 0x04) != 0;

                map_points.push(PpdMapPoint::Road {
                    x: px,
                    y: pz,
                    z: py,
                    neighbors,
                    r#type: "road".to_string(),
                    nav_flags: serde_json::json!({
                        "isStart": is_start,
                        "isBase": is_base,
                        "isExit": is_exit,
                    }),
                    nav_node: serde_json::json!({
                        "node0": (nav_node_flags & 0x01) != 0,
                        "node1": (nav_node_flags & 0x02) != 0,
                        "node2": (nav_node_flags & 0x04) != 0,
                        "node3": (nav_node_flags & 0x08) != 0,
                        "node4": (nav_node_flags & 0x10) != 0,
                        "node5": (nav_node_flags & 0x20) != 0,
                        "node6": (nav_node_flags & 0x40) != 0,
                        "nodeCustom": (nav_node_flags & 0x80) != 0,
                    }),
                    lanes_left,
                    lanes_right,
                    offset,
                });
            }
        }
    }

    // Parse trigger points
    let mut trigger_points = Vec::with_capacity(num_trigger_points);
    if trigger_points_ptr > 0 && trigger_points_ptr < buffer.len() {
        let mut cur = &buffer[trigger_points_ptr..];
        for _ in 0..num_trigger_points {
            let _id = cur.read_u32::<LittleEndian>().map_err(|e| e.to_string())?;
            let action_tok = cur.read_u64::<LittleEndian>().map_err(|e| e.to_string())?;
            let _range = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let _delay = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let _dist = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let _flags = cur.read_u32::<LittleEndian>().map_err(|e| e.to_string())?;
            let px = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let _py = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let pz = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let _n1 = cur.read_i32::<LittleEndian>().map_err(|e| e.to_string())?;
            let _n2 = cur.read_i32::<LittleEndian>().map_err(|e| e.to_string())?;

            trigger_points.push(PpdTriggerPoint {
                x: px,
                y: pz,
                action: token_to_string(action_tok),
            });
        }
    }

    // Parse nav curves
    let mut nav_curves = Vec::with_capacity(num_nav_curves);
    if nav_curves_ptr > 0 && nav_curves_ptr < buffer.len() {
        let mut cur = &buffer[nav_curves_ptr..];
        for _ in 0..num_nav_curves {
            let token = cur.read_u64::<LittleEndian>().map_err(|e| e.to_string())?;
            let flags = cur.read_u32::<LittleEndian>().map_err(|e| e.to_string())?;
            let end_node = cur.read_u8().map_err(|e| e.to_string())?;
            let end_lane = cur.read_u8().map_err(|e| e.to_string())?;
            let start_node = cur.read_u8().map_err(|e| e.to_string())?;
            let start_lane = cur.read_u8().map_err(|e| e.to_string())?;

            let sx = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let sy = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let sz = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let ex = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let ey = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let ez = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;

            let sqw = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let sqx = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let sqy = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let sqz = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;

            let eqw = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let eqx = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let eqy = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let eqz = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;

            let length = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;

            let mut next_lines = [0i32; 4];
            for line in &mut next_lines {
                *line = cur.read_i32::<LittleEndian>().map_err(|e| e.to_string())?;
            }
            let mut prev_lines = [0i32; 4];
            for line in &mut prev_lines {
                *line = cur.read_i32::<LittleEndian>().map_err(|e| e.to_string())?;
            }

            let count_next = cur.read_u32::<LittleEndian>().map_err(|e| e.to_string())? as usize;
            let count_prev = cur.read_u32::<LittleEndian>().map_err(|e| e.to_string())? as usize;
            let semaphore_id = cur.read_i32::<LittleEndian>().map_err(|e| e.to_string())?;
            let traffic_rule = cur.read_u64::<LittleEndian>().map_err(|e| e.to_string())?;
            let nav_node_index = cur.read_u32::<LittleEndian>().map_err(|e| e.to_string())?;

            nav_curves.push(PpdNavCurve {
                nav_node_index,
                start: get_xyzr([sx, sy, sz], [sqw, sqx, sqy, sqz]),
                end: get_xyzr([ex, ey, ez], [eqw, eqx, eqy, eqz]),
                next_lines: next_lines[0..count_next.min(4)].to_vec(),
                prev_lines: prev_lines[0..count_prev.min(4)].to_vec(),
                semaphore_id,
                token: token_to_string(token),
                flags,
                start_node,
                start_lane,
                end_node,
                end_lane,
                length,
                traffic_rule: token_to_string(traffic_rule),
            });
        }
    }

    // Parse semaphores
    let mut semaphores = Vec::with_capacity(num_semaphores);
    if semaphores_ptr > 0 && semaphores_ptr < buffer.len() {
        let mut cur = &buffer[semaphores_ptr..];
        let unknown_words = if version >= 24 { 5 } else { 1 };
        for _ in 0..num_semaphores {
            let px = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let py = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let pz = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let qw = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let qx = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let qy = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let qz = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;

            let sem_type = cur.read_u32::<LittleEndian>().map_err(|e| e.to_string())?;
            let id = cur.read_u32::<LittleEndian>().map_err(|e| e.to_string())?;
            let intervals = [
                cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?,
                cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?,
                cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?,
                cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?,
            ];
            let cycle = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
            let profile = cur.read_u64::<LittleEndian>().map_err(|e| e.to_string())?;
            for _ in 0..unknown_words {
                cur.read_u32::<LittleEndian>().map_err(|e| e.to_string())?;
            }

            semaphores.push(PpdSemaphore {
                x: px,
                y: pz,
                z: py,
                rotation: get_xyzr([px, py, pz], [qw, qx, qy, qz]).rotation,
                r#type: sem_type,
                id,
                intervals,
                cycle,
                profile: token_to_string(profile),
            });
        }
    }

    // Parse nav nodes
    let nav_nodes = if num_nav_nodes > 0 && nav_nodes_ptr > 0 && nav_nodes_ptr < buffer.len() {
        let mut cur = &buffer[nav_nodes_ptr..];
        let mut parsed_nodes = Vec::with_capacity(num_nav_nodes);
        for _ in 0..num_nav_nodes {
            let node_type_byte = cur.read_u8().map_err(|e| e.to_string())?;
            let end_index = cur.read_u16::<LittleEndian>().map_err(|e| e.to_string())?;
            let connection_count = cur.read_u8().map_err(|e| e.to_string())? as usize;

            let conn_capacity = if version > 22 { 8 } else { 4 };
            let mut connections = Vec::new();

            for k in 0..conn_capacity {
                let target_nav_node_index =
                    cur.read_u16::<LittleEndian>().map_err(|e| e.to_string())?;
                let conn_len = cur.read_f32::<LittleEndian>().map_err(|e| e.to_string())?;
                let curve_indices_count = cur.read_u8().map_err(|e| e.to_string())? as usize;
                let mut curve_indices = Vec::with_capacity(8);
                for _ in 0..8 {
                    curve_indices.push(cur.read_u16::<LittleEndian>().map_err(|e| e.to_string())?);
                }
                if k < connection_count {
                    curve_indices.truncate(curve_indices_count);
                    connections.push(PpdNavNodeConnection {
                        target_nav_node_index,
                        curve_indices,
                        length: conn_len,
                    });
                }
            }

            parsed_nodes.push(PpdNavNode {
                r#type: if node_type_byte == 0 {
                    "physical".to_string()
                } else {
                    "ai".to_string()
                },
                end_index,
                connections,
            });
        }
        serde_json::to_value(parsed_nodes).unwrap_or(serde_json::Value::Bool(false))
    } else {
        serde_json::Value::Bool(false)
    };

    // Some modded prefabs reference dropped base-road points from the
    // original map-point array; drop those stale indices so consumers
    // (e.g. the generator's lane geometry) never see out-of-range neighbors.
    let mp_len = map_points.len() as i32;
    for mp in &mut map_points {
        let keep = |ns: &mut Vec<i32>| {
            ns.retain(|&i| 0 <= i && i < mp_len);
        };
        match mp {
            PpdMapPoint::Polygon { neighbors, .. } => keep(neighbors),
            PpdMapPoint::Road { neighbors, .. } => keep(neighbors),
        }
    }

    Ok(PrefabDescription {
        nodes,
        spawn_points,
        map_points,
        trigger_points,
        nav_curves,
        nav_nodes,
        semaphores,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::{FRAC_1_SQRT_2, FRAC_PI_2};

    /// A prefab with nothing but two semaphores, facing opposite ways.
    fn prefab_with_semaphores(version: u32, record_words: usize) -> Vec<u8> {
        let has_nav_nodes = version >= 22;
        let counts = if has_nav_nodes { 11 } else { 10 };
        let pointers = counts + 1;
        let start = 1 + counts + pointers;
        let mut words = vec![0u32; start];
        words[0] = version;
        words[1 + 3] = 2;
        words[1 + counts + 3] = (start * 4) as u32;
        for (id, qy) in [(0, FRAC_1_SQRT_2), (3, -FRAC_1_SQRT_2)] {
            let mut record: Vec<u32> = [10.0 + id as f32, 1.0, 20.0, FRAC_1_SQRT_2, 0.0, qy, 0.0]
                .map(f32::to_bits)
                .to_vec();
            record.extend([2, id]);
            record.extend([15.0f32, 2.0, 23.0, 2.0, 21.0].map(f32::to_bits));
            record.extend([1, 0]);
            record.resize(record_words, 0);
            words.extend(record);
        }
        words.into_iter().flat_map(u32::to_le_bytes).collect()
    }

    #[test]
    fn reads_every_semaphore_of_old_and_new_prefabs() {
        for (version, record_words) in [(21, 17), (23, 17), (25, 21)] {
            let prefab = parse_prefab_ppd(&prefab_with_semaphores(version, record_words)).unwrap();
            let [first, second] = prefab.semaphores.as_slice() else {
                panic!("version {version}");
            };
            assert_eq!((first.id, second.id), (0, 3), "version {version}");
            assert_eq!((second.x, second.y, second.z), (13.0, 20.0, 1.0));
            assert_eq!(second.r#type, 2);
            assert_eq!(second.intervals, [15.0, 2.0, 23.0, 2.0]);
            assert_eq!(second.cycle, 21.0);
            assert_eq!(second.profile, first.profile);
            assert!((first.rotation.abs() - 2.0 * FRAC_PI_2).abs() < 1e-5);
            assert!(second.rotation.abs() < 1e-5);
        }
    }
}
