pub const ALLOWED_MEAN: f64 = 1.0;
pub const ALLOWED_LEVELS: u8 = 4;
pub const ALLOWED_SHARE: f64 = 0.999;

pub struct Difference {
    pub mean: f64,
    pub largest: u8,
    pub share_within_allowed: f64,
}

impl Difference {
    pub fn between(a: &[u8], b: &[u8]) -> Self {
        assert_eq!(a.len(), b.len(), "the mattes differ in size");
        let distances = || a.iter().zip(b).map(|(a, b)| a.abs_diff(*b));
        let pixels = a.len() as f64;
        Self {
            mean: distances().map(f64::from).sum::<f64>() / pixels,
            largest: distances().max().unwrap_or(0),
            share_within_allowed: distances().filter(|&d| d <= ALLOWED_LEVELS).count() as f64
                / pixels,
        }
    }

    pub fn passes(&self) -> bool {
        self.mean <= ALLOWED_MEAN && self.share_within_allowed >= ALLOWED_SHARE
    }
}
