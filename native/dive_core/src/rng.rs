//! PCG32 (XSH-RR), identical to dive/rng.py.

const MULT: u64 = 6364136223846793005;
const INC: u64 = 1442695040888963407;

#[derive(Clone, Debug)]
pub struct Pcg32 {
    pub state: u64,
}

impl Pcg32 {
    pub fn new(seed: u64) -> Self {
        let mut r = Pcg32 { state: 0 };
        r.next_u32();
        r.state = r.state.wrapping_add(seed);
        r.next_u32();
        r
    }

    pub fn from_state(state: u64) -> Self {
        Pcg32 { state }
    }

    pub fn next_u32(&mut self) -> u32 {
        let old = self.state;
        self.state = old.wrapping_mul(MULT).wrapping_add(INC);
        let xorshifted = (((old >> 18) ^ old) >> 27) as u32;
        let rot = (old >> 59) as u32;
        xorshifted.rotate_right(rot)
    }

    /// Uniform-ish integer in [0, n) exactly as Python's `below` (modulo, n > 0): one draw, or two
    /// for an n that the 32 bits of one do not reach.
    pub fn below(&mut self, n: i64) -> i64 {
        assert!(n != 0, "rng.below(0): there is no number to pick (an empty list?)");
        if n > 1 << 32 {
            let high = (self.next_u32() as u64) << 32;
            return ((high | self.next_u32() as u64) % n as u64) as i64;
        }
        (self.next_u32() as i64) % n
    }
}
