# 입력 훅: 게임이 직접 입력 읽기

[English](../input_hook.md) · 한국어

`look.json`의 `input`은 키를 명령으로 바꾸는 표다(축과 버튼).
마우스나, 표로 적을 수 없는 키 해석은 게임의 Rust 코드가 **입력 훅**으로 한다.
`look.json`의 키 표는 그대로 함께 쓴다.

## 1. 쓰는 법

게임의 `impl Game`에 두 가지를 더한다.

```rust
const CUSTOM_INPUT: bool = true;

fn input(w: &W, i: &dive_core::Input) -> Vec<Value> {
    let Some(m) = i.mouse else { return Vec::new() };       // 포인터가 게임 화면 밖
    if m.left.pressed {
        return vec![json!({"type": "place", "x": m.x as i64, "y": m.y as i64})];
    }
    Vec::new()
}
```

예: `native/games/swarm/src/lib.rs`의 `input` (마우스 왼쪽을 누르고 있으면 포인터 쪽으로 쏜다).

## 2. 받는 것 (`dive_core::Input`)

| 값 | 뜻 |
| :--- | :--- |
| `mouse` | 포인터가 게임 화면 안에 있을 때만 있다 |
| `mouse.x`, `mouse.y` | 세계 좌표(엔티티 단위). 카메라를 거친 값이다 |
| `mouse.sx`, `mouse.sy` | 게임 화면 픽셀(`look.json`의 `screen`, 왼쪽 위가 0,0) |
| `mouse.left`, `right`, `middle` | 각각 `down`(누르고 있음), `pressed`(지난번 뒤로 눌림), `released`(지난번 뒤로 뗌). 화면 밖에서 뗀 것은 포인터가 돌아왔을 때 `released`로 온다(끌기가 끝나지 않고 남지 않게) |
| `mouse.wheel` | 지난번 뒤로 굴린 양. 휠 한 칸이 1이고 위가 양수다. 터치패드는 1보다 작은 값이 여러 번 온다 |
| `keys_held`, `held("A")` | 누르고 있는 키 |
| `keys_pressed`, `pressed("Space")` | 지난번 뒤로 눌린 키. 그사이에 벌써 뗀 것도 있다 |
| `screen` | 게임 화면 크기 |
| `text` | 지난번 뒤로 입력한 글자. 한글처럼 조합하는 글자는 완성된 것이 들어온다. `TEXT_INPUT`을 켠 게임만 받는다 |
| `composing` | 아직 조합하고 있는 글자의 지금 모습(`ㅅ`, `사`). 완성되면 비고, 그 글자는 `text`로 들어온다 |
| `pads` | 게임패드들. 자리가 바뀌지 않는다: 첫째 패드가 빠져도 둘째는 `pads[1]`로 남고, 빠진 자리는 아무것도 누르지 않은 패드로 보이다가 새로 연결된 패드가 차지한다 |
| `pads[n].held`, `held("PadA")` | 누르고 있는 버튼 |
| `pads[n].pressed`, `pressed("PadA")` | 지난번 뒤로 눌린 버튼 |
| `pads[n].left`, `right` | 스틱의 기울기 `[x, y]`, -1–1. 오른쪽과 아래가 양수다. 가운데 근처(0.15 미만)는 0이다 |
| `pads[n].lt`, `rt` | 트리거를 누른 정도, 0–1 |

**메뉴 뒤의 입력.** 메뉴, 신고 칸, 되감아 보기가 닫히면 그때 누르고 있던 것을 모두 뗄 때까지 훅에는 아무것도 눌리지 않은 것으로 보인다(메뉴를 고른 Space가 점프가 되지 않는다). 다시 들을 때 이미 누르고 있는 것은 방금 눌린 것으로도 센다.

**마우스로 여는 일시정지 메뉴.** `pause_menu`는 키와 패드로 열린다. 마우스만 쓰는 사람에게는 버튼이 필요하다. 버튼을 그리고(`draw_hook.md`), 클릭하면 명령을 돌려준다. 그러면 규칙이 `asked`를 `true`로 두고, `look.json`이 메뉴를 연다: `"auto_menus": [{"if": "asked", "menu": "pause"}]`. 열린 메뉴는 게임을 일시정지하므로 규칙은 거기서 되돌린다: `fn paused(w: &mut W, _: &[Value]) { w.g.asked = false; }`. (`systems`에서 되돌리지 않는다. 명령과 같은 틱에 불리므로 창이 보기 전에 꺼지고, 메뉴는 열리지 않는다.) 저절로 열리는 메뉴가 다 그렇듯 0.5초 뒤부터 키와 클릭을 받는다.

**글자 입력.** 타이핑 게임이나 이름 입력처럼 글자가 필요하면 게임에 `const TEXT_INPUT: bool = true;`를 둔다. 그러면 창이 운영체제의 글자 입력(한글 조합 등)을 게임 창에서 받는다. 글자는 명령에 담아 규칙으로 보낸다(예: `{"type": "type", "text": "가"}`). 조합하고 있는 글자는 운영체제가 보여 주지 않으므로, 바뀔 때마다 명령으로 보내 완성된 글자 뒤에 이어서 그린다. 보내지 않으면 치는 사람에게는 늘 한 글자가 덜 보인다.

```rust
let mut out = Vec::new();
if !i.text.is_empty() { out.push(json!({"type": "type", "text": i.text})); }
if i.composing != w.g.composing { out.push(json!({"type": "compose", "text": i.composing})); }
```

글자 입력을 켜면 한글 상태에서 `W`, `A` 같은 키가 글자로 조합되므로, 키로 움직이는 게임과 섞어 쓸 때는 주의한다.

**게임패드.** 버튼만 필요하면 훅 없이 `look.json`의 키 목록에 `PadA` 같은 이름을 적는다. 스틱의 기울기(아날로그 이동, 조준)가 필요할 때 훅에서 `pads`를 읽는다.

키 이름은 `look.json`과 같다(`look_json.md`의 input: 글자, 숫자, 방향키, 기호 키 `Comma` 등, `Backspace`, `RightShift` …). 창이 자기 단축키로 쓰는 키(`F12`, `Escape`, `R`, `P`, `F11`, 개발자 도구가 켜져 있으면 되감기의 `LeftBracket`)를 여기서 읽으려면 `look.json`의 `window_keys`에서 그 단축키를 끄거나 옮긴다.

## 3. 규칙

* **명령만 돌려준다.** 훅은 세계를 읽기만 하고(`&W`), 게임의 명령 목록을 돌려준다. 명령은 여느 명령처럼 `validate`를 거치고 녹화된다. 그래서 재생과 해시가 그대로 맞는다.
* **바뀔 때만 보낸다.** 훅은 틱을 진행할 때마다 불린다. "누르고 있는 동안 유지되는" 명령은 세계의 지금 값과 다를 때만 보낸다. 매번 보내면 녹화가 명령으로 가득 찬다.
* **세계 밖의 상태를 두지 않는다.** 훅은 기억이 없다. 필요한 것은 세계(`w`)와 이번 입력(`i`)에서 읽는다.
* **`look.json`의 키 표와 함께 돈다.** 키 표의 명령이 먼저, 훅의 명령이 그다음에 들어간다. `TEXT_INPUT`을 켠 게임은 반대다: 답을 내는 Enter는 마지막 글자를 끝맺는 Enter이기도 해서, 훅이 보내는 글자가 먼저 들어가야 한다. 키 표의 키를 누른 뒤에 친 글자는 그다음 번 `text`로 온다(다음 답의 첫 글자다).
* **일시정지 중의 클릭과 키 누름은 버린다.** 다시 시작할 때 뒤늦게 실행되지 않는다.
* **오류가 나도 창은 돈다.** `input`이 패닉하면 창에 "입력 코드 오류"를 알리고 `look.json`의 키만 쓴다. 한 번에 받는 명령은 64개까지다.

## 4. 동작

* 창은 틱을 진행하기 직전에 규칙 쪽에 `{"op": "input", "wid", "input": {...}}`를 보낸다. 답은 `{"cmds": [...]}`다.
* 입력 재생(`--inputs`), 스크린샷, 게이트웨이(AI의 MCP 도구)는 훅을 부르지 않는다. 그쪽은 명령을 직접 준다.
* 코어: `native/dive_core/src/input.rs`. 창: `native/dive_play/src/window/time.rs`의 `input_hook`.
