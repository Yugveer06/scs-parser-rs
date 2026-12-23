use serde::Serialize;

// uids are serialized as unprefixed lowercase hex strings (the format of
// the TypeScript parser this was ported from).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Uid(pub u64);

impl Uid {
    /// Sorts uids the way their hex text sorts, so `100` comes before `ff`.
    pub fn hex_text_order(self) -> (u64, u32) {
        let leading_zero_bits = (self.0 | 1).leading_zeros() & !3;
        (self.0 << leading_zero_bits, 64 - leading_zero_bits)
    }
}

/// A game token: up to 13 characters packed into a base-38 integer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Token(pub u64);

const TOKEN_CHARACTERS: &[u8; 38] = b"\x000123456789abcdefghijklmnopqrstuvwxyz_";

impl Token {
    pub fn with_str<R>(self, use_text: impl FnOnce(&str) -> R) -> R {
        let mut text = [0u8; 13];
        let mut length = 0;
        let mut rest = self.0;
        while rest != 0 {
            let digit = (rest % 38) as usize;
            if digit != 0 {
                text[length] = TOKEN_CHARACTERS[digit];
                length += 1;
            }
            rest /= 38;
        }
        use_text(std::str::from_utf8(&text[..length]).expect("token characters are ASCII"))
    }
}

impl Serialize for Token {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.with_str(|text| s.serialize_str(text))
    }
}

const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";

impl Serialize for Uid {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut buf = [0u8; 16];
        let mut v = self.0;
        let mut i = buf.len();
        loop {
            i -= 1;
            buf[i] = HEX_DIGITS[(v & 0xf) as usize];
            v >>= 4;
            if v == 0 {
                break;
            }
        }
        // Safety: `buf[i..]` is populated exclusively from ASCII `HEX_DIGITS`.
        let hex = unsafe { std::str::from_utf8_unchecked(&buf[i..]) };
        s.serialize_str(hex)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Node {
    pub uid: Uid,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub rotation: f64,
    #[serde(rename = "rotationQuat")]
    pub rotation_quat: [f32; 4],
    #[serde(rename = "forwardItemUid")]
    pub forward_item_uid: Uid,
    #[serde(rename = "backwardItemUid")]
    pub backward_item_uid: Uid,
    #[serde(rename = "forwardCountryId")]
    pub forward_country_id: u8,
    #[serde(rename = "backwardCountryId")]
    pub backward_country_id: u8,
    #[serde(rename = "sectorX")]
    pub sector_x: i32,
    #[serde(rename = "sectorY")]
    pub sector_y: i32,
}

#[derive(Debug, Clone, Serialize)]
pub struct Railing {
    #[serde(rename = "rightRailing")]
    pub right_railing: String,
    #[serde(rename = "rightRailingOffset")]
    pub right_railing_offset: i16,
    #[serde(rename = "leftRailing")]
    pub left_railing: String,
    #[serde(rename = "leftRailingOffset")]
    pub left_railing_offset: i16,
}

#[derive(Debug, Clone, Serialize)]
pub struct Road {
    pub uid: Uid,
    #[serde(rename = "type")]
    pub r#type: u32,
    pub x: f64,
    pub y: f64,
    #[serde(rename = "dlcGuard")]
    pub dlc_guard: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
    /// Secret road (item flag bit 16): unmarked on the in-game map.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secret: Option<bool>,
    #[serde(rename = "roadLookToken")]
    pub road_look_token: String,
    #[serde(rename = "startNodeUid")]
    pub start_node_uid: Uid,
    #[serde(rename = "endNodeUid")]
    pub end_node_uid: Uid,
    pub railings: Vec<Railing>,
    pub length: f64,
    #[serde(rename = "sectorX")]
    pub sector_x: i32,
    #[serde(rename = "sectorY")]
    pub sector_y: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub maybe_divided: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Prefab {
    pub uid: Uid,
    #[serde(rename = "type")]
    pub r#type: u32,
    pub x: f64,
    pub y: f64,
    #[serde(rename = "dlcGuard")]
    pub dlc_guard: u32,
    pub token: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
    /// Secret prefab (item flag bit 5).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secret: Option<bool>,
    #[serde(rename = "nodeUids")]
    pub node_uids: Vec<Uid>,
    #[serde(rename = "originNodeIndex")]
    pub origin_node_index: u16,
    #[serde(rename = "sectorX")]
    pub sector_x: i32,
    #[serde(rename = "sectorY")]
    pub sector_y: i32,
}

#[derive(Debug, Clone, Serialize)]
pub struct MapArea {
    pub uid: Uid,
    #[serde(rename = "type")]
    pub r#type: u32,
    pub x: f64,
    pub y: f64,
    #[serde(rename = "dlcGuard")]
    pub dlc_guard: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draw_over: Option<bool>,
    #[serde(rename = "nodeUids")]
    pub node_uids: Vec<Uid>,
    pub color: u32,
    #[serde(rename = "sectorX")]
    pub sector_x: i32,
    #[serde(rename = "sectorY")]
    pub sector_y: i32,
}

#[derive(Debug, Clone, Serialize)]
pub struct CityArea {
    pub uid: Uid,
    #[serde(rename = "type")]
    pub r#type: u32,
    pub x: f64,
    pub y: f64,
    pub token: String,
    pub hidden: bool,
    pub width: f32,
    pub height: f32,
    #[serde(rename = "sectorX")]
    pub sector_x: i32,
    #[serde(rename = "sectorY")]
    pub sector_y: i32,
}

#[derive(Debug, Clone, Serialize)]
pub struct FerryItem {
    pub uid: Uid,
    #[serde(rename = "type")]
    pub r#type: u32,
    pub x: f64,
    pub y: f64,
    pub token: String,
    pub train: bool,
    #[serde(rename = "prefabUid")]
    pub prefab_uid: Uid,
    #[serde(rename = "nodeUid")]
    pub node_uid: Uid,
    #[serde(rename = "sectorX")]
    pub sector_x: i32,
    #[serde(rename = "sectorY")]
    pub sector_y: i32,
}

#[derive(Debug, Clone, Serialize)]
pub struct CompanyItem {
    pub uid: Uid,
    #[serde(rename = "type")]
    pub r#type: u32,
    pub x: f64,
    pub y: f64,
    pub token: String,
    #[serde(rename = "cityToken")]
    pub city_token: String,
    #[serde(rename = "prefabUid")]
    pub prefab_uid: Uid,
    #[serde(rename = "nodeUid")]
    pub node_uid: Uid,
    #[serde(rename = "sectorX")]
    pub sector_x: i32,
    #[serde(rename = "sectorY")]
    pub sector_y: i32,
}

#[derive(Debug, Clone, Serialize)]
pub struct Cutscene {
    pub uid: Uid,
    #[serde(rename = "type")]
    pub r#type: u32,
    pub x: f64,
    pub y: f64,
    #[serde(rename = "dlcGuard")]
    pub dlc_guard: u32,
    pub flags: u32,
    pub tags: Vec<String>,
    #[serde(rename = "nodeUid")]
    pub node_uid: Uid,
    #[serde(rename = "actionStringParams")]
    pub action_string_params: Vec<String>,
    #[serde(rename = "sectorX")]
    pub sector_x: i32,
    #[serde(rename = "sectorY")]
    pub sector_y: i32,
}

#[derive(Debug, Clone, Serialize)]
pub struct Trigger {
    pub uid: Uid,
    #[serde(rename = "type")]
    pub r#type: u32,
    pub x: f64,
    pub y: f64,
    #[serde(rename = "dlcGuard")]
    pub dlc_guard: u32,
    pub actions: Vec<(String, Vec<String>)>,
    #[serde(rename = "nodeUids")]
    pub node_uids: Vec<Uid>,
    #[serde(rename = "sectorX")]
    pub sector_x: i32,
    #[serde(rename = "sectorY")]
    pub sector_y: i32,
}

#[derive(Debug, Clone, Serialize)]
pub struct Sign {
    pub uid: Uid,
    #[serde(rename = "type")]
    pub r#type: u32,
    pub x: f64,
    pub y: f64,
    pub token: String,
    #[serde(rename = "nodeUid")]
    pub node_uid: Uid,
    #[serde(rename = "textItems")]
    pub text_items: Vec<String>,
    #[serde(rename = "sectorX")]
    pub sector_x: i32,
    #[serde(rename = "sectorY")]
    pub sector_y: i32,
}

#[derive(Debug, Clone, Serialize)]
pub struct Model {
    pub uid: Uid,
    #[serde(rename = "type")]
    pub r#type: u32,
    pub x: f64,
    pub y: f64,
    pub token: String,
    #[serde(rename = "nodeUid")]
    pub node_uid: Uid,
    pub scale: Scale,
    #[serde(rename = "sectorX")]
    pub sector_x: i32,
    #[serde(rename = "sectorY")]
    pub sector_y: i32,
}

#[derive(Debug, Clone, Serialize)]
pub struct Scale {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

#[derive(Debug, Clone, Serialize)]
pub struct Terrain {
    pub uid: Uid,
    #[serde(rename = "type")]
    pub r#type: u32,
    pub x: f64,
    pub y: f64,
    #[serde(rename = "startNodeUid")]
    pub start_node_uid: Uid,
    #[serde(rename = "endNodeUid")]
    pub end_node_uid: Uid,
    pub length: f32,
    #[serde(rename = "sectorX")]
    pub sector_x: i32,
    #[serde(rename = "sectorY")]
    pub sector_y: i32,
}

#[derive(Debug, Clone, Serialize)]
pub struct Building {
    pub uid: Uid,
    #[serde(rename = "type")]
    pub r#type: u32,
    pub x: f64,
    pub y: f64,
    pub scheme: String,
    #[serde(rename = "startNodeUid")]
    pub start_node_uid: Uid,
    #[serde(rename = "endNodeUid")]
    pub end_node_uid: Uid,
    #[serde(rename = "sectorX")]
    pub sector_x: i32,
    #[serde(rename = "sectorY")]
    pub sector_y: i32,
}

#[derive(Debug, Clone, Serialize)]
pub struct CurveSubcurve {
    pub model: String,
    pub look: String,
    #[serde(rename = "numBuildings")]
    pub num_buildings: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Curve {
    pub uid: Uid,
    #[serde(rename = "type")]
    pub r#type: u32,
    pub x: f64,
    pub y: f64,
    pub subcurves: Vec<CurveSubcurve>,
    #[serde(rename = "startNodeUid")]
    pub start_node_uid: Uid,
    #[serde(rename = "endNodeUid")]
    pub end_node_uid: Uid,
    #[serde(rename = "sectorX")]
    pub sector_x: i32,
    #[serde(rename = "sectorY")]
    pub sector_y: i32,
}

#[derive(Debug, Clone, Serialize)]
pub struct Checkpoint {
    pub route: String,
    pub checkpoint: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct TrajectoryItem {
    pub uid: Uid,
    #[serde(rename = "type")]
    pub r#type: u32,
    pub x: f64,
    pub y: f64,
    #[serde(rename = "nodeUids")]
    pub node_uids: Vec<Uid>,
    pub checkpoints: Vec<Checkpoint>,
    #[serde(rename = "sectorX")]
    pub sector_x: i32,
    #[serde(rename = "sectorY")]
    pub sector_y: i32,
}

#[derive(Debug, Clone, Serialize)]
pub struct MapOverlayInternal {
    pub uid: Uid,
    pub x: f64,
    pub y: f64,
    #[serde(rename = "dlcGuard")]
    pub dlc_guard: u32,
    #[serde(rename = "overlayType")]
    pub overlay_type: u32,
    pub token: String,
    #[serde(rename = "nodeUid")]
    pub node_uid: Uid,
    #[serde(rename = "sectorX")]
    pub sector_x: i32,
    #[serde(rename = "sectorY")]
    pub sector_y: i32,
}

#[derive(Debug, Clone)]
pub enum Item {
    Terrain(Terrain),
    Building(Building),
    Road(Road),
    Prefab(Prefab),
    Model(Model),
    Company(CompanyItem),
    MapOverlay(MapOverlayInternal),
    Ferry(FerryItem),
    City(CityArea),
    Trigger(Trigger),
    Sign(Sign),
    Curve(Curve),
    TrajectoryItem(TrajectoryItem),
    MapArea(MapArea),
    Cutscene(Cutscene),
}

impl Item {
    pub fn uid(&self) -> u64 {
        match self {
            Item::Terrain(i) => i.uid.0,
            Item::Building(i) => i.uid.0,
            Item::Road(i) => i.uid.0,
            Item::Prefab(i) => i.uid.0,
            Item::Model(i) => i.uid.0,
            Item::Company(i) => i.uid.0,
            Item::MapOverlay(i) => i.uid.0,
            Item::Ferry(i) => i.uid.0,
            Item::City(i) => i.uid.0,
            Item::Trigger(i) => i.uid.0,
            Item::Sign(i) => i.uid.0,
            Item::Curve(i) => i.uid.0,
            Item::TrajectoryItem(i) => i.uid.0,
            Item::MapArea(i) => i.uid.0,
            Item::Cutscene(i) => i.uid.0,
        }
    }
}

impl Serialize for Item {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Item::Terrain(i) => i.serialize(s),
            Item::Building(i) => i.serialize(s),
            Item::Road(i) => i.serialize(s),
            Item::Prefab(i) => i.serialize(s),
            Item::Model(i) => i.serialize(s),
            Item::Company(i) => i.serialize(s),
            Item::MapOverlay(i) => i.serialize(s),
            Item::Ferry(i) => i.serialize(s),
            Item::City(i) => i.serialize(s),
            Item::Trigger(i) => i.serialize(s),
            Item::Sign(i) => i.serialize(s),
            Item::Curve(i) => i.serialize(s),
            Item::TrajectoryItem(i) => i.serialize(s),
            Item::MapArea(i) => i.serialize(s),
            Item::Cutscene(i) => i.serialize(s),
        }
    }
}

#[derive(Debug, Clone)]
pub enum Divider {
    Building(Building),
    Curve(Curve),
}

impl Serialize for Divider {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Divider::Building(i) => i.serialize(s),
            Divider::Curve(i) => i.serialize(s),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Poi {
    #[serde(rename = "prefabUid", skip_serializing_if = "Option::is_none")]
    pub prefab_uid: Option<Uid>,
    #[serde(rename = "prefabPath", skip_serializing_if = "Option::is_none")]
    pub prefab_path: Option<String>,
    #[serde(rename = "sectorX")]
    pub sector_x: i32,
    #[serde(rename = "sectorY")]
    pub sector_y: i32,
    pub x: f64,
    pub y: f64,
    pub r#type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(rename = "dlcGuard", skip_serializing_if = "Option::is_none")]
    pub dlc_guard: Option<u32>,
    #[serde(rename = "itemNodeUids", skip_serializing_if = "Option::is_none")]
    pub item_node_uids: Option<Vec<Uid>>,
    #[serde(rename = "fromItemType", skip_serializing_if = "Option::is_none")]
    pub from_item_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(rename = "nodeUid", skip_serializing_if = "Option::is_none")]
    pub node_uid: Option<Uid>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_text_order_matches_sorting_the_text() {
        let mut uids: Vec<Uid> = [0, 1, 0xf, 0x10, 0xff, 0x100, 0x1000, 0x2935, u64::MAX]
            .into_iter()
            .flat_map(|v: u64| [v, v.wrapping_add(1), v.rotate_left(20)])
            .map(Uid)
            .collect();
        let mut expected = uids.clone();
        expected.sort_by_key(|uid| format!("{:x}", uid.0));
        uids.sort_by_key(|uid| uid.hex_text_order());
        assert_eq!(uids, expected);
    }

    #[test]
    fn token_text_covers_every_length() {
        let text = |value| Token(value).with_str(str::to_owned);
        assert_eq!(text(0), "");
        assert_eq!(text(1), "0");
        assert_eq!(text(37), "_");
        // A zero digit between two characters is skipped.
        assert_eq!(text(38 * 38 + 1), "00");
        assert_eq!(text(u64::MAX).len(), 13);
    }
}
