"""Delve tuning constants. Integer units: 1 px = 256 sub, 1 tile = 16 px, 60 ticks = 1 s.

Rules: games/delve/docs/game_spec.md.
"""

SUB = 256
TILE = 16 * SUB

# Player
P_W = 12 * SUB
P_H = 12 * SUB
SPEED = 320                # sub/tick along one axis
DIAG = SPEED * 181 // 256  # per axis when moving diagonally (~ SPEED / sqrt 2)
MAX_HP = 5
INVULN = 60                # ticks of invulnerability after taking damage
KNOCK = 512                # knockback speed (sub/tick)
KNOCK_TICKS = 8            # input is ignored while knocked back
RESPAWN_DELAY = 60

# Sword
SWING_TICKS = 10           # the hitbox exists for this many ticks after a swing starts
SWING_COOLDOWN = 20        # ticks from swing start until the next swing may start
REACH = 14 * SUB           # hitbox depth in front of the player
SWORD_W = 16 * SUB         # hitbox width across the facing direction

# Slime
S_W = 14 * SUB
S_H = 14 * SUB
SLIME_HP = 2
SLIME_SPEED = 128
CHASE_RADIUS = 5 * TILE    # chases when the player's centre is this close on both axes
WANDER_MIN = 30            # ticks between wander direction changes: WANDER_MIN..WANDER_MAX
WANDER_MAX = 90
STUN = 20                  # ticks a hit slime is knocked back and does not act

# Pickups
ITEM = 10 * SUB


def clamp(v: int, lo: int, hi: int) -> int:
    return lo if v < lo else hi if v > hi else v


def sign(v: int) -> int:
    return (v > 0) - (v < 0)
