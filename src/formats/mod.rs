pub mod dds;
pub mod pmg;
pub mod ppd;

pub fn token_to_string(mut n: u64) -> String {
    let letters = b"\x000123456789abcdefghijklmnopqrstuvwxyz_";
    let mut s = String::new();
    loop {
        let idx = (n % 38) as usize;
        let c = letters[idx] as char;
        if c != '\x00' {
            s.push(c);
        }
        n /= 38;
        if n == 0 {
            break;
        }
    }
    s
}
