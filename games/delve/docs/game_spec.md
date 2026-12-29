# Delve 게임 명세 (탑다운 던전 액션)

> Dive Engine의 두 번째 게임(M1 E4). 엔진(`dive/`)을 고치지 않고 `games/delve/`만으로 만들었다.
> 수치는 `games/delve/consts.py`가 기준이다.

## 1. 단위와 틱
* 모든 위치·속도는 정수. `1 px = 256 sub`, `1 tile = 16 px = 4096 sub`. 60틱 = 1초.
* 위에서 내려다보는 화면이라 중력이 없다. **y는 아래로 갈수록 커진다.**
* 한 틱의 순서: `intent`(플레이어 입력) → `ai`(슬라임) → `physics`(이동·벽 충돌, 그다음 문) → `interactions`(칼, 접촉 피해, 아이템, 출구) → `hazards`(구덩이, 죽음·부활) → `timers`.

## 2. 맵

| 글자 | 의미 |
| :--- | :--- |
| `.` | 바닥 |
| `#` | 벽 (통과 못 함, 맵 밖도 벽) |
| `o` | 구덩이 |
| `P` | 플레이어 시작 위치 (정확히 1개) |
| `S` | 슬라임 |
| `D` | 잠긴 문 |
| `k` | 열쇠 |
| `g` | 보석 |
| `h` | 하트 |
| `E` | 출구 |

## 3. 조작 (명령)
* `move {dx, dy}`: 각각 -1, 0, 1. 바뀔 때까지 유지된다.
* `attack {pressed}`: 누르는 순간(false → true) 한 번 휘두른다. 다시 휘두르려면 떼었다 눌러야 한다.

## 4. 플레이어
* 크기 12×12 px. 속도는 한 축으로 움직일 때 축당 `SPEED`(320 sub/틱), 대각선이면 축당 `DIAG`(226).
* **바라보는 방향**(`face_x`, `face_y`)은 4방향 중 하나다. 움직이면 바뀐다: 지금 바라보는 방향의 키가 계속 눌려 있으면 그대로, 아니면 가로 입력이 있을 때 가로, 없으면 세로. 시작은 아래(0, 1).
* 체력 `hp` 최대 5. 피해를 받으면 `INVULN`(60)틱 무적, `KNOCK_TICKS`(8)틱 동안 피해를 준 쪽 반대로 `KNOCK`(512) 속도로 밀리며 입력이 무시된다.
* `hp`가 0이 되면 죽는다(`player_died`). `RESPAWN_DELAY`(60)틱 뒤 시작 위치에서 체력이 가득 찬 채 부활한다(`respawned`). 보석·열쇠는 잃지 않는다.

## 5. 칼
* 휘두르면(`swing` 이벤트) `SWING_TICKS`(10)틱 동안 바라보는 방향 앞에 판정 상자가 생긴다: 깊이 `REACH`(14 px), 폭 `SWORD_W`(16 px), 플레이어 중심에 맞춘다.
* 다음 휘두르기는 시작부터 `SWING_COOLDOWN`(20)틱 뒤부터 가능하다. 그 전에 누른 입력은 버려진다.
* 한 번 휘두를 때 같은 슬라임은 **한 번만** 맞는다.
* 밀려나는 중(knockback)에는 휘두를 수 없다.

## 6. 슬라임
* 크기 14×14 px, `hp` 2, 속도 128 (대각선이면 축당 90).
* 플레이어 중심과의 거리가 가로·세로 모두 `CHASE_RADIUS`(5타일) 이내면 플레이어 쪽으로 쫓아간다(`chasing`, 처음 알아챌 때 `slime_noticed`). 아니면 30–90틱마다 정지·4방향 중 하나를 무작위로 골라 돌아다닌다(무작위는 월드 RNG만 쓴다).
* 구덩이 위로 중심이 들어가는 걸음은 하지 않는다.
* 칼에 맞으면 `hp` −1(`enemy_hit`). 0이 되면 죽는다(`enemy_killed`). 살아남으면 `STUN`(20)틱 동안 행동하지 않고, 그중 처음 8틱은 플레이어 반대쪽으로 밀려난다. 밀려서 중심이 구덩이에 들어가면 떨어져 죽는다(`enemy_fell`).
* 플레이어와 겹치면(무적이 아닐 때) 플레이어 `hp` −1(`player_damaged`).

## 7. 구덩이
* 플레이어 **중심**이 구덩이 타일 위에 오면 떨어진다(`fell_in_pit`): `hp` −1, 마지막으로 구덩이에 전혀 걸치지 않았던 위치로 돌아가고 무적이 된다. `hp`가 0이 되면 죽는다(원인 `pit`).

## 8. 문, 아이템, 출구
* 닫힌 문은 플레이어와 슬라임을 모두 막는다. 열쇠(`keys` > 0)를 가진 플레이어가 부딪히면 열쇠 1개를 쓰고 열린다(`door_opened`, 문은 `alive: false`).
* 보석: `gems` +1(`gem_collected`). 열쇠: `keys` +1(`key_collected`). 하트: 체력이 최대보다 적을 때만 집으며 `hp` +1(`heart_collected`).
* 출구에 닿으면 레벨 완료(`world.completed`, `level_complete` 한 번).

## 9. 이벤트 목록
`swing`, `slime_noticed`, `enemy_hit`, `enemy_killed`, `enemy_fell`, `player_damaged`, `player_died`, `respawned`, `fell_in_pit`, `door_opened`, `gem_collected`, `key_collected`, `heart_collected`, `level_complete`.
