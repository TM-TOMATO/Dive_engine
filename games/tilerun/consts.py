"""Tilerun tuning constants. All units are integers: 1 px = 256 sub, 1 tile = 16 px.

Integer-only math keeps the
simulation bit-exact across runs and platforms.
"""

SUB = 256
TILE = 16 * SUB

# Player
P_W = 12 * SUB
P_H = 14 * SUB
GRAVITY = 64
MAX_FALL = 1536
RUN_ACC = 48
RUN_MAX = 384
FRICTION = 64
JUMP_V = -1280
JUMP_CUT = -512
COYOTE = 6
JUMP_BUFFER = 6
MAX_HP = 3
INVULN = 90
STOMP_BOUNCE = -768
KNOCK_VX = 256
KNOCK_VY = -512
RESPAWN_DELAY = 60

# Walker
W_W = 16 * SUB
W_H = 16 * SUB
WALKER_SPEED = 128
WALKER_MAX_PAUSE = 30

# Moving platform
PLAT_W = 32 * SUB
PLAT_H = 8 * SUB
PLAT_DEFAULT_SPEED = 64

# Pickups / triggers
COIN_SIZE = 8 * SUB

# Spike hitbox inside its tile (px offsets)
SPIKE_X0 = 2 * SUB
SPIKE_X1 = 14 * SUB
SPIKE_Y0 = 8 * SUB


def clamp(v: int, lo: int, hi: int) -> int:
    return lo if v < lo else hi if v > hi else v


def sign(v: int) -> int:
    return (v > 0) - (v < 0)
