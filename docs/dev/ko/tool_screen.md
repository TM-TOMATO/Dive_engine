# 도구 화면: 게임이 직접 그리는 개발자 도구

[English](../tool_screen.md) · 한국어

부품(값, 표, 버튼)으로 안 되는 도구는 게임이 직접 그린다: 지도, 그래프, 경로, 타일을 칠하는 격자. 개발자 도구의 탭에 화면을 하나 두면, 규칙의 코드가 그 화면을 그리고 그 위의 마우스를 읽어 명령으로 돌려준다. 게임 화면의 그리기 훅(`draw_hook.md`)과 입력 훅(`input_hook.md`)을 도구에서 쓰는 것이다.

견본: Swarm의 "지도" 탭 (`games/swarm/look.json`, `native/games/swarm/src/lib.rs`의 `tool_draw`, `tool_input`). 타일 게임은 Tilerun과 Delve의 "지도" 탭 (`native/games/tilerun/src/dev.rs`, `native/games/delve/src/dev.rs`의 `draw`, `input`).

지도처럼 넓게 보는 화면은 탭 줄의 "새 창으로"로 떼어 게임 옆에 두고 볼 수 있다(2026-12-23). 화면은 창의 폭에 맞춰 커진다.

## 1. 탭에 화면을 둔다 (`look.json`)

```json
"tabs": [{"name": "지도", "parts": [
  {"part": "select", "label": "놓을 적", "name": "kind", "choices": ["drone", "brute"]},
  {"part": "screen", "name": "map", "size": [320, 180]}
]}]
```

* `name`: 화면의 이름(영문자, 숫자, 밑줄). 규칙의 코드가 이 이름으로 어느 화면인지 안다.
* `size`: 화면의 크기를 **화면 자신의 단위**로 적는다(기본 `[320, 180]`, 각각 16에서 2048). 도구의 폭에 맞춰 통째로 늘거나 줄어든다(다른 부품과 나란히 놓는 `row` 안에서는 적힌 크기보다 커지지 않는다). 그리는 좌표와 마우스 좌표는 언제나 이 단위다.

## 2. 규칙이 그린다 (`Game::tool_draw`)

```rust
fn tool_draw(w: &W, t: &dive_core::Tool, c: &mut dive_core::Canvas) {
    if t.name != "map" {
        return;
    }
    c.rect(0.0, 0.0, t.size[0], t.size[1], "#0b0f1c");
    let k = t.size[0] / WIDE as f64;   // WIDE: 세계의 폭 (엔티티 좌표로)
    for id in w.ids_where(|e| e.alive) {
        let e = w.get(id).unwrap();
        c.circle(e.x as f64 * k, e.y as f64 * k, 3.0, "#e0556a");
        if t.selected == Some(id) {
            c.circle_line(e.x as f64 * k, e.y as f64 * k, 6.0, 1.5, "#fbbf24");
        }
    }
}
```

`Tool`이 알려 주는 것:

| | |
| :--- | :--- |
| `t.name`, `t.size` | 어느 화면인지, 그 크기 |
| `t.input.mouse` | 화면 위의 마우스 (`x`, `y`, 버튼 `left`/`right`/`middle`의 `down`/`pressed`/`released`, `wheel`은 한 칸이 1). 화면 밖이면 `None`. 화면에서 시작한 끌기는 밖에서도 이어진다 |
| `t.from` | 바로 앞 프레임에 마우스가 있던 곳. 그사이에 버튼을 눌렀으면 누른 곳. 손이 빠르면 그사이에 여러 칸을 지난다 (`TileMap::passed`, 3.1절) |
| `t.input.keys_held`, `keys_pressed` | 마우스가 화면 위에 있는 동안의 키. 어딘가에 글이나 수를 적고 있을 때와 되감아 볼 때는 비어 있다 |
| `t.values`, `t.text("kind")`, `t.number("n")`, `t.on("god")` | 같은 탭에서 `name`을 붙인 부품의 값. 붓 고르기, 크기 같은 도구의 설정은 부품으로 두고 여기서 읽는다 |
| `t.selected` | 도구에서 고른 엔티티의 id. 아무도 고르지 않았으면 `None` |
| `t.stroke()` | 지금 끌면서 칠하는 중인 칸들 (3.1절) |

* 캔버스는 게임 화면의 것과 같다(`rect`, `circle`, `line`, `poly`, `text`, `sprite`, 여럿을 한 번에 그리는 것). 레이어와 카메라는 여기서 뜻이 없다.
* 쓰지 않는 것: 셰이더, 그려 넣는 그림(`begin_picture`), 코드로 만든 그림(`picture`). 들어 있으면 나머지만 그리고 화면 아래에 알린다.
* 읽기만 한다. 순간, 마우스, 탭의 값이 바뀔 때 다시 불린다. 마우스 아래의 강조 같은 것은 `t.input.mouse`를 보고 그린다.
* 되감아 볼 때는 그 순간이 그려진다.

**타일 게임의 지도: `dive_core::TileMap`.** 레벨 전체를 화면에 맞춰 줄이고, 마우스가 어느 칸 위에 있는지 알려 준다. 지도 위에는 글 한 줄 자리(14)가 남는다.

```rust
let m = dive_core::TileMap::new(&w.scene, TILE, t);          // TILE: 엔티티 좌표로 한 칸
m.tiles(&w.scene, c, |ch| if ch == b'#' { "#6b5a48" } else { "#1a2038" });   // 글자마다의 색
m.thing(c, e.b.rect(), "#e0556a", t.selected == Some(e.id));   // 엔티티 하나 (고른 것은 테두리)
if let Some(tile) = m.hover(t) {
    m.mark(c, tile, "#ffffff");
    m.words(c, "클릭: walker 놓기", "#c8d0e8");
}
```

`m.nearest(t, 것들)`은 마우스가 올라가 있는 것의 id다. 겹쳐 있으면 맨 위의 것, 아무것도 없으면 가장 가까운 것이다. 오른쪽 클릭으로 고를 때 쓴다. 것들은 **그리는 차례대로** 넘긴다(나중에 그린 것이 위다). 제자리에 있는 큰 것(출구, 깃발)을 먼저, 플레이어를 맨 나중에 그리면 가려지는 것이 없다(두 게임의 `things`).

## 3. 마우스를 명령으로 (`Game::tool_input`)

```rust
fn tool_input(w: &W, t: &dive_core::Tool) -> Vec<Value> {
    let Some(p) = t.input.mouse.filter(|_| t.name == "map") else { return Vec::new() };
    if p.left.pressed {
        return vec![json!({"type": "dev_spawn_at", "kind": t.text("kind"), "x": to_world(p.x), "y": to_world(p.y)})];
    }
    if p.right.pressed {
        return nearest(w, p).map(dive_core::Tool::select).into_iter().collect();
    }
    Vec::new()
}
```

* 돌려준 것은 **규칙의 명령**이다. 여느 명령처럼 검사를 거쳐 다음 틱에 들어가고 리포트에 기록된다. 이름을 `DEV_COMMANDS`에 적는다 (`making_a_game.md`의 "개발용 명령"). 규칙이 거절하면 화면 아래에 이유가 보인다.
* `Tool::select(id)`는 명령이 아니라 도구에 하는 말이다: 그 엔티티가 도구에서 고른 것이 된다 (엔티티 목록에 보이고, 탭의 명령에서 `"$selected"`가 그 id다).
* 휠에 답한 화면은 휠을 가진 것이다: 그동안 탭은 움직이지 않는다. 답하지 않은 휠은 여느 자리에서처럼 탭을 움직인다. 화면을 누른 뒤에는 키보드가 개발자 창에 남는다(코드가 키를 쓸 수 있으므로). 다른 부품은 누르고 나면 게임으로 돌아간다.
* 버튼이 눌려 있거나 바뀔 때, 휠이 돌 때, 화면 위에서 키가 눌릴 때만 불린다. 마우스가 그냥 지나갈 때는 불리지 않는다. 끌면서 칠하는 도구는 지금 상태와 다를 때만 명령을 낸다(안 그러면 프레임마다 기록이 쌓인다). 한 번에 64개까지(레벨 파일을 고치는 것(3.1절)은 1024개까지).
* 읽기만 한다. 세계를 바꾸는 것은 명령뿐이다.

## 3.1 레벨 파일을 고친다 (`Tool::tile`, `Tool::shift`, `Tool::level`, `Tool::undo`)

명령은 그 플레이만 바꾼다. 맵과 배치를 **게임에 남기려면** 레벨 파일을 고친다. `tool_input`이 명령 대신 아래의 것을 돌려주면 창이 지금 레벨의 파일을 고쳐 쓰고 레벨을 처음부터 다시 시작한다 (2026-12-26, `goal.md` 3절의 저장 통로).

```rust
if p.left.down {
    return m.passed(t).into_iter().map(|at| dive_core::Tool::tile(at, '#')).collect();      // 그 칸들의 글자를 바꾼다
}
```

`m.passed(t)`는 바로 앞 프레임부터 마우스가 지나온 칸들이다. 지금 있는 칸만 주는 `m.hover(t)`로 칠하면 손이 빠를 때 사이가 빈다.

| | |
| :--- | :--- |
| `Tool::tile((tx, ty), 글자)` | 레벨 파일의 그 칸을 그 글자로. 타일도, 엔티티를 놓는 글자(`P`, `c`)도 된다 |
| `Tool::shift((ax, ay), (bx, by))` | 한 칸에 있는 것을 다른 칸으로 옮긴다 (머리말 `props`에 적힌 그것의 값도 함께 간다). 하나뿐이어야 하는 것(플레이어)에 쓴다 |
| `Tool::level(글)` | 레벨 파일 전체를 이 글로. 타일 레벨이 아닌 게임(`.json` 레벨)이 쓴다 |
| `Tool::undo()` | 도구로 한 마지막 수정을 되돌린다. 탭의 버튼으로도 된다: `{"part": "button", "label": "되돌리기", "command": {"tool": "undo"}}` |

* **끄는 동안은 모으고, 마우스를 떼면 한 번에 쓴다.** 끌며 칠한 칸들은 한 번의 수정이고, 되돌리기도 그 한 번을 통째로 되돌린다. 칠하는 중인 칸은 `t.stroke()`로 읽어 그 자리에 미리 그린다 (`TileMap::tiles`는 스스로 그린다). 전체 글(`Tool::level`)은 그 끌기에서 앞서 낸 것을 모두 대신한다: 끌면서 레벨을 만들어 가는 도구는 `t.pending[0]["text"]`에서 이어 간다. 끄는 동안 다른 레벨이 시작되면 저장하지 않고 알림으로 알린다.
* 쓰기 전에 규칙이 그 레벨로 시작할 수 있는지 본다. 안 되면(플레이어를 지움 등) 파일은 그대로이고 화면 아래에 이유가 보인다. 바뀐 것이 없으면 아무 일도 하지 않는다.
* 머리말, 빈 줄, 줄 끝 문자는 그대로 둔다. 짧은 줄은 빈칸 글자로 채운다. `props`에 값이 적힌 것을 옮기거나 그 위를 칠할 때만(칠하면 그것의 값은 빠진다) 머리말을 새로 쓴다: 나머지는 내용이 같고, 키의 차례와 줄 나눔은 엔진이 정한다.
* 되감아 보는 중, 리포트를 다시 보는 중, 리포트를 쓰는 중에는 고치지 않는다(리포트는 화면에 보이는 그 순간의 것인데, 고친 레벨은 처음부터 시작한다).
* 지금 하는 판이 레벨 파일에 있는 것과 같아야 한다. 다른 폴더에 있는 레벨의 저장이나 레벨을 고치기 전의 저장을 불러온 뒤에는, 레벨을 다시 시작할 때까지 고치지 않고 이유를 알린다(되돌리기는 된다).
* AI나 편집기가 그 파일을 막 고친 때에는 칠한 칸이 그 새 글에 들어간다. 옮기기(`Tool::shift`)와 전체 글(`Tool::level`)은 잠시 뒤 레벨이 다시 시작될 때까지 거절한다.
* 고친 것은 공용 작업 기록에 "사용자"의 줄로 남는다(슬라이더로 맞춘 조정값도 같다). AI는 `recent_work`에서 내가 손으로 한 일을 본다. AI가 일하는 동안 고친 레벨은 그 AI의 변경을 되돌려도 내가 마지막으로 고친 그대로 남는다.
* 고친 뒤에 레벨 파일이 다른 곳에서 바뀌었으면 되돌리기를 하지 않는다.
* 견본: 새 게임의 "맵" 탭 (`devtools/templates/rust_game/lib.rs`의 `tool_draw`, `tool_input`).

## 4. 알아 둘 것

* **멈춘 동안에는 명령이 쌓인다.** 개발자 도구의 "멈춤"은 틱을 세우므로, 그동안 화면을 눌러 낸 명령은 "한 틱"이나 "계속"을 누를 때 들어간다. 멈춘 채로 명령을 보내야 하는 도구는 게임의 일시정지를 쓴다: 그때는 틱이 흐르고, `Game::paused(w, commands)`가 명령을 받는다. 규칙에 `const COMMANDS_IN_PAUSE: bool = true;`를 함께 적는다(적지 않으면 도구의 명령은 일시정지가 끝난 뒤에 들어간다). 레벨을 고치는 것(3.1절)은 명령이 아니라서 기다리지 않는다.
* 되감아 보는 동안에도 불리지만 명령은 들어가지 않고, 화면 아래에 그렇게 보인다. `Tool::select`는 된다: 그 순간의 것을 고른다.
* 코드가 실패하면(패닉) 그 화면 아래에 이유가 보이고, 세계와 다른 탭은 그대로다.
* 내보낸 게임에는 개발자 도구가 없으므로 이 코드는 불리지 않는다.
* 레벨 편집기가 필요한 게임은 이 방식으로 자기 것을 만든다: 격자를 그리고, 누른 칸을 3.1절의 것으로 레벨 파일에 쓴다. 엔진은 범용 레벨 편집기를 두지 않고, 게임의 도구가 쓰는 저장 통로만 둔다 (`goal.md` 3절).

## 5. 테스트에서

규칙만: 서버에 `{"op": "tool_draw", "wid", "tool": {"name", "size", "input", "values", "selected"}}`와 `{"op": "tool_input", ...}`를 보낸다 (`native/games/swarm/src/lib.rs`의 테스트). 규칙 크레이트 안에서는 `Tool::from_json`으로 만들어 바로 부른다 (`native/games/delve/tests/dev.rs`).

창까지: 스크립트 줄 `{"t": "do_tool", "tab": "지도", "part": "map", "click": [80, 50], "button": "left"}` (`tests/test_own.py`, 레벨을 칠하는 것은 `tests/test_new_game.py`, 세 게임의 모든 버튼은 `tests/test_tool_tabs.py`).
