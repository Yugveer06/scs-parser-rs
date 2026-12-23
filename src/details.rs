use crate::types::{Token, Uid};
use serde::Serialize;

/// One record of a `*Details` style output file: the decoded item body followed
/// by the fields every item shares.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DetailRecord {
    #[serde(flatten)]
    pub body: DetailBody,
    pub uid: Uid,
    pub item_flags: u32,
    pub x: f64,
    pub y: f64,
    pub bounds: [f32; 4],
    pub sector_x: i32,
    pub sector_y: i32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
pub enum DetailBody {
    Road(RoadDetail),
    Prefab(PrefabDetail),
    Tunnel(TunnelDetail),
    FuelPump(FacilityDetail),
    Garage(GarageDetail),
    Service(FacilityDetail),
    BusStop(BusStopDetail),
    TrafficRule(TrafficRuleDetail),
    Gate(GateDetail),
    Sign(SignDetail),
}

impl DetailBody {
    /// Every output file is written, including those without records.
    pub const KINDS: [&'static str; 10] = [
        "roadDetails",
        "prefabDetails",
        "tunnels",
        "fuelPumps",
        "garages",
        "services",
        "busStops",
        "trafficRules",
        "gates",
        "signDetails",
    ];

    pub fn kind(&self) -> &'static str {
        match self {
            Self::Road(_) => "roadDetails",
            Self::Prefab(_) => "prefabDetails",
            Self::Tunnel(_) => "tunnels",
            Self::FuelPump(_) => "fuelPumps",
            Self::Garage(_) => "garages",
            Self::Service(_) => "services",
            Self::BusStop(_) => "busStops",
            Self::TrafficRule(_) => "trafficRules",
            Self::Gate(_) => "gates",
            Self::Sign(_) => "signDetails",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoadDetail {
    pub flags1: u8,
    pub flags2: u16,
    pub material: Token,
    pub start_node_uid: Uid,
    pub end_node_uid: Uid,
    pub road_look: Token,
    pub dlc_guard: u8,
    pub length: f32,
    pub right_lanes_variant: Token,
    pub left_lanes_variant: Token,
    pub right_template_variant: Token,
    pub left_template_variant: Token,
    pub right_edge_right: Token,
    pub right_edge_left: Token,
    pub left_edge_right: Token,
    pub left_edge_left: Token,
    pub right_profile: Token,
    pub right_profile_coef: f32,
    pub left_profile: Token,
    pub left_profile_coef: f32,
    pub right_template_look: Token,
    pub left_template_look: Token,
    pub right_road_height: i32,
    pub left_road_height: i32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrefabDetail {
    pub semaphore_profile: Token,
    pub model: Token,
    pub variant: Token,
    pub parts: Vec<Token>,
    pub node_uids: Vec<Uid>,
    pub connected_item_uids: Vec<Uid>,
    pub ferry_link: Uid,
    pub origin_index: u16,
    pub node_terrain: Vec<(Token, f32)>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TunnelDetail {
    pub width: f32,
    pub height: f32,
    pub fog_mask_preset_id: i32,
    pub node_uid: Uid,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FacilityDetail {
    pub node_uid: Uid,
    pub prefab_uid: Uid,
    pub child_item_uids: Vec<Uid>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GarageDetail {
    pub city_name: Token,
    pub garage_type: u32,
    pub node_uid: Uid,
    pub prefab_uid: Uid,
    pub child_item_uids: Vec<Uid>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BusStopDetail {
    pub city_name: Token,
    pub prefab_uid: Uid,
    pub node_uid: Uid,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrafficRuleDetail {
    pub tags: Vec<Token>,
    pub node_uids: Vec<Uid>,
    pub rule_id: Token,
    pub range: f32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GateDetail {
    pub model: Token,
    pub node_uids: Vec<Uid>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SignDetail {
    pub token: Token,
    pub node_uid: Uid,
    pub look: Token,
    pub variant: Token,
    pub boards: Vec<[Token; 3]>,
    pub override_template: String,
    pub override_boards: Vec<SignBoardOverride>,
    pub items: Vec<SignTemplateItem>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SignBoardOverride {
    pub area_name: Token,
    pub flags: u8,
    pub offset: Option<[i8; 2]>,
    pub template: Option<Token>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SignTemplateItem {
    pub id: u32,
    pub area_name: Token,
    pub attributes: Vec<SignAttribute>,
}

/// Written as `[type, index, value]`.
#[derive(Debug, Clone, Serialize)]
pub struct SignAttribute(pub u16, pub u32, pub SignAttributeValue);

#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
pub enum SignAttributeValue {
    None,
    I8(i8),
    I32(i32),
    U32(u32),
    F32(f32),
    Text(String),
    Uid(Uid),
}
