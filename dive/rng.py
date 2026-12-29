"""PCG32 random generator. State is a single int so it fits in snapshots."""

M64 = (1 << 64) - 1
MULT = 6364136223846793005
INC = 1442695040888963407


class Pcg32:
    def __init__(self, seed: int = 0, state: int | None = None):
        if state is not None:
            self.state = state & M64
            return
        self.state = 0
        self.next_u32()
        self.state = (self.state + (seed & M64)) & M64
        self.next_u32()

    def next_u32(self) -> int:
        old = self.state
        self.state = (old * MULT + INC) & M64
        xorshifted = (((old >> 18) ^ old) >> 27) & 0xFFFFFFFF
        rot = old >> 59
        return ((xorshifted >> rot) | (xorshifted << ((-rot) & 31))) & 0xFFFFFFFF

    def below(self, n: int) -> int:
        """Uniform-ish int in [0, n): one draw, or two for an n that the 32 bits of one do not reach."""
        if n > 1 << 32:
            high = self.next_u32() << 32
            return (high | self.next_u32()) % n
        return self.next_u32() % n
