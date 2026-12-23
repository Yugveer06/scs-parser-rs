use crate::types::Token;

pub mod dds;
pub mod pmg;
pub mod ppd;

pub fn token_to_string(n: u64) -> String {
    Token(n).with_str(str::to_owned)
}
