# 판정식(Assertion) DSL

> v1.0 — 구현: `dive/assertions.py`. 버그 리포트를 "고쳐졌는지 기계가 판단할 수 있는 조건"으로 바꾸는 JSON 언어. 임의 코드 실행 없이 리플레이 프레임(틱별 상태 + 이벤트)에 대해서만 평가한다.

## 1. 구조
```json
{"kind": "never", "range": {"from": "keyframe", "to": "end"}, "pred": {"overlaps_solid": "player"}}
```
* `range.from` / `range.to`: 정수 틱, `"keyframe"`, `"end"`, `"trigger"`, `"trigger+60"`, `"trigger-30"`. `to`를 리포트 끝 이후로 잡으려면 `evaluate_assertion(..., extra_ticks=N)`.
* `kind`:
  | kind | 의미 |
  | :--- | :--- |
  | `always` / `never` | 구간 모든 틱에서 `pred` 참 / 거짓 |
  | `eventually` | 한 번 이상 참 |
  | `count` | 참인 틱 수를 `op`, `value`와 비교 |
  | `after` | `when`이 참인 각 틱 t마다 [t, t+`within`] 안에 `pred`가 참 |

## 2. 술어 (pred)
| 형태 | 의미 |
| :--- | :--- |
| `{"cmp": [A, op, B]}` | `== != < <= > >=`. 한쪽 값이 없으면(None) 거짓 |
| `{"and": [...]}` `{"or": [...]}` `{"not": p}` | 논리 |
| `{"event": "player_damaged", "where": {"by": 7}}` | 이번 틱에 이벤트 발생. `where` 값에 `"$e"` 사용 가능 |
| `{"overlaps_solid": ref}` | 엔티티가 고체 타일과 겹침 |
| `{"crossed_oneway": ref}` | 이번 틱에 단방향 발판(타일 `=` 또는 이동 발판)의 윗면을 위→아래로 통과 |
| `{"overlaps": ["player", "$e"]}` | 두 엔티티가 겹침 |
| `{"entities_overlap": ["walker", "walker"]}` | 해당 종류 두 엔티티가 겹침 |
| `{"any": kind, "pred": p}` / `{"all": ...}` | 살아 있는 해당 종류 엔티티에 대해 양화, `p` 안에서 `$e`로 참조 |

## 3. 값
| 형태 | 의미 |
| :--- | :--- |
| `{"path": "player.vy"}` | 현재 틱 값. ref: `player`, `e:7`, `$e`. 필드: 엔티티의 모든 필드 + 파생 `bottom`, `right`, `cx`, `cy` |
| `{"path": "input.move"}` | 입력 상태 (`move`, `jump`) |
| `{"prev": "player.bottom"}` | 직전 틱 값 |
| `{"delta": "$e.x", "window": 40}` | N틱 전 대비 변화량 |
| `{"streak": "$e.x"}` | 현재 값이 연속으로 유지된 프레임 수 (현재 포함) |
| `{"since_start": "player.score"}` | 구간 시작 대비 변화량 |
| `{"ticks_since": "jumped", "exclude_current": true}` | 마지막 해당 이벤트 이후 경과 틱 (없으면 10^9) |
| `{"count_events": "coin_collected", "distinct": "coin_id"}` | 구간 시작부터 현재까지 이벤트 수 (distinct: 서로 다른 값 수) |
| 숫자 / 문자열 / bool | 리터럴 |

단위: 위치·속도는 서브픽셀(256/px, 4096/타일), 시간은 틱(60/초).

## 4. 결과
```json
{"pass": false, "first_fail_tick": 1534, "witness": {"player.y@1534": 16000, "solid_tile@1534": [12, 6]},
 "replay": {"same_build": true, "divergence_tick": null}}
```

## 5. 좋은 판정식의 조건 (평가에서 확인)
1. **버그 빌드에서 FAIL, 정상 빌드에서 PASS.**
2. 정상 코드의 다른 녹화에서도 PASS (특정 틱 하나에만 맞춘 식이 아닐 것).
3. 증상을 기술해야 하며 구현을 기술하면 안 됨 (예: "이 함수가 이 값을 쓴다" 대신 "발판을 뚫고 떨어지지 않는다").
