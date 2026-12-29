# Dive Engine

[English](README.md) · 한국어

AI와 함께 2D 게임을 만드는 엔진. 게임 규칙은 정해진 입력에 늘 같은 결과를 내고, 플레이는 녹화된다. 그래서 사람이 창에서 `F12`로 남긴 버그 리포트를 AI가 그대로 재생해서 고치고, 고쳤는지 판정식으로 확인한다.

* **내가 정한다.** 게임마다 필요한 도구(슬라이더, 칠하는 지도, 무언가를 놓는 버튼)는 AI가 만들고, 손으로 바꾼 것은 게임에 남는다. 맞춘 값은 `tune.json`에, 칠한 맵은 그 레벨의 파일에 남고, 내보낸 게임에도 들어간다.
* **무료 오픈소스** (MIT 또는 Apache-2.0). 엔진은 무료지만, AI가 고치고 만드는 부분에는 Claude Code나 Codex 같은 코딩 에이전트의 구독이 따로 필요하다.
* **상태**: 알파 이전. Windows와 Linux. 엔진 코어, Rust 규칙, 게임 창, 개발자 도구, 내보내기, AI 루프가 동작한다 → [목표](docs/dev/ko/goal.md), [로드맵](docs/dev/roadmap.md)(영어)
* 엔진은 한국어 시스템에서는 한국어로, 그 밖에서는 영어로 말한다(터미널의 명령은 대부분 영어로 답한다). 이 저장소의 게임들은 두 언어로 적혀 있다. `DIVE_LANG=ko`나 `DIVE_LANG=en`으로 직접 정한다. 게이트웨이가 창의 AI 대화에 적는 말까지 바꾸려면 `.mcp.json`의 `env`에도 적는다.

## 준비물

| 무엇 | 왜 |
| :--- | :--- |
| [uv](https://docs.astral.sh/uv/) (Python 3.12 이상) | 게이트웨이, 실행기, 테스트 |
| Rust 툴체인 (`cargo`) 1.96 이상 | 게임 규칙과 게임 창을 빌드한다 |
| Windows만: Visual Studio Build Tools의 "C++를 사용한 데스크톱 개발"(Desktop development with C++). 큰 내려받기다 | Rust가 실행 파일을 만들 때 그 안의 링커를 쓴다. Visual Studio에 이 항목을 이미 깔았으면 그것으로 된다 |
| Linux만: `build-essential`, `pkg-config`, `libasound2-dev`, `libudev-dev` | C 컴파일러와 링커, 라이브러리 찾기, 소리와 게임패드 |
| 선택: Claude Code나 Codex 같은 코딩 에이전트 | 창의 프롬프트를 받아 게임을 고친다 |

## 시작하기

```powershell
git clone https://github.com/TM-TOMATO/Dive_engine
cd Dive_engine
uv sync
uv run dive doctor                 # 빌드에 필요한 것이 다 있는지 보고, 없는 것은 설치하는 명령을 알려 준다
uv run dive play --game delve      # 게임 창과 개발자 도구. 첫 실행은 빌드에 몇 분 걸리고 진행 상황이 보인다
uv run dive new mygame             # 새 게임의 뼈대 (규칙, look.json, 첫 레벨). 카드·퍼즐·이야기처럼 지도가 없으면 --plain
uv run dive play --game mygame
uv run dive export mygame          # 남에게 줄 실행 파일 하나로 (dist/mygame/)
```

* git이 없으면 GitHub 페이지의 "Code > Download ZIP"으로 받아도 된다.
* `dive play`는 `dive-play`와, `dive new`는 `python devtools/new_game.py`와, `dive export`는 `python -m dive.export`와 같다. `uv run dive games`는 이 저장소의 게임을 적는다.
* 레벨을 적지 않으면 그 게임의 첫 레벨이 열린다. 다른 레벨은 이름을 적는다: `uv run dive-play arena_1 --game swarm`.
* 창은 둘이 뜬다. **게임 창**은 내보낸 게임과 똑같이 게임만 보여 주고, **개발자 창**(DevTool)은 따로 돈다. Windows에서는 DevTool 패널이 게임 창 옆에, 프롬프트가 게임 창 아래에 붙어 게임 창을 따라다닌다. 패널의 위쪽을 잡고 끌면 떨어지고, 게임 창의 변 가까이에 놓으면 다시 붙는다. 패널 가장자리의 탭을 누르면 접히고(게임 창 옆에 탭만 남는다) 다시 누르면 펼쳐진다. 패널은 작업 표시줄과 Alt+Tab 목록에 나오지 않고, 게임 창을 앞에 가져오면 같이 올라온다. 다른 운영체제에서는 옮기고 크기를 바꾸는 보통 창 하나다. 멈춤, 한 틱, 되감기는 개발자 창에서 하고 그 결과가 게임 창에 보인다. 게임 화면 위에 도구가 그리는 것은 가리킨 대상의 표시와 가리키는 동안의 십자 커서뿐이다. 개발자 창을 닫아도 게임은 계속되고, `F12`를 누르면 다시 열린다. 두 창은 서로 다른 프로세스라서 개발자 창을 닫거나 옮겨도 게임은 그대로 돈다(닫은 개발자 창은 `F12`로 다시 열리고, 하던 대화가 남아 있다).
* 창이 알리는 말(레벨을 새로 읽음, 빌드 실패 등)은 개발자 창의 프롬프트 위 한 줄에 뜨고, 그 줄을 누르면 지금까지의 알림이 모두 보인다.
* 게임 창에서 `F12`를 누르면 게임이 멈춘다. 무엇이 이상한지 적고 Enter를 누르면 그때까지의 플레이(긴 플레이는 마지막 30초 남짓)가 그 말과 함께 버그 리포트로 남는다. Esc를 누르면 남기지 않고 계속한다.
* 코드, `look.json`, 그림, 레벨을 고치면 열린 창에 바로 반영된다.
* 지도가 있는 새 게임에는 바로 쓸 수 있는 도구가 있다: 플레이어의 속도를 맞추는 **조정** 탭과, 레벨을 칠해 그 레벨의 파일에 저장하는 **맵** 탭(되돌리기 포함).
* 게임 만드는 법: [making_a_game.md](docs/dev/ko/making_a_game.md). 보이는 것의 형식: [look_json.md](docs/dev/ko/look_json.md). 게임이 직접 그리는 도구: [tool_screen.md](docs/dev/ko/tool_screen.md). AI와 만들 때 게임을 내 것으로 남기는 장치: [own_look.md](docs/dev/ko/own_look.md). 내보내기: [exporting.md](docs/dev/ko/exporting.md). 게임이 더할 수 있는 코드: 그리기([draw_hook.md](docs/dev/ko/draw_hook.md)), 입력([input_hook.md](docs/dev/ko/input_hook.md)), 소리([sound_hook.md](docs/dev/ko/sound_hook.md)), 시계 같은 바깥의 값([outside_values.md](docs/dev/ko/outside_values.md)). 버그를 찾게 하기: [hunting.md](docs/dev/ko/hunting.md).

## AI 에이전트와 연결하기
쓰는 코딩 에이전트(Claude Code, Codex 등)에 게이트웨이를 MCP로 **한 번** 등록하면, 이 저장소의 모든 게임에서 창의 프롬프트가 그 대화창으로 갑니다 (`.mcp.json` 예):
```json
{"mcpServers": {"dive": {"command": "uv", "args": ["run", "python", "-m", "dive.gateway.server"],
  "env": {"DIVE_HOME": "."}}}}
```
Claude Code는 이것을 저장소 폴더에 `.mcp.json`으로 저장하고, 그 폴더에서 `claude`를 켠 뒤 서버를 승인합니다. `DIVE_HOME`이 `.`이라 그 폴더에서만 됩니다.
* 게임마다 따로 등록하지 않습니다. 새 게임을 만들어도 등록은 그대로입니다. 에이전트는 `list_games`로 게임을 보고 `use_game`으로 고르며, 창에서 온 요청은 어느 게임의 것인지 함께 와서 저절로 그 게임으로 갑니다.
* **게임 둘을 같이**: 창을 둘 열면 됩니다(`uv run dive-play --game swarm`, `uv run dive-play --game delve`). 대화창 하나가 두 창의 요청을 온 순서대로 받습니다. 대화창 둘이 하나씩 맡게 하려면 각 대화창에 "swarm 창만 받아줘"처럼 말합니다.
* 게임 하나에 묶인 연결도 됩니다: `env`에 `"DIVE_GAME": "delve"`를 적으면 그 연결은 그 게임만 봅니다(전에 등록해 둔 것은 그대로 씁니다).
* 대화창에서 "게임 창 열어줘"라고 하거나 직접 창을 열면, 에이전트가 창의 피드백을 받을지 **먼저 묻습니다** (게이트웨이 안내문).
* 허락하면 에이전트가 `wait_for_player_request`로 기다렸다가, 프롬프트 입력을 그때의 버그 리포트, 게임 화면, 붙인 파일과 함께 받아 고치고 `reply_to_player`로 DevTool에 진행 상황을 보여 줍니다. 창을 닫으면 대기가 끝납니다.
* 대화창이 연결되어 있지 않으면 요청은 리포트와 함께 저장되어, 대화창이 연결될 때까지 기다립니다(■로 그만 기다릴 수 있습니다). 스스로 실행되는 것은 없습니다. 연결 없이도 처리되게 하려면 `--fallback claude`로 열어, 실행기가 Claude Code를 직접 띄우게 합니다. 이 자동 실행은 게임 폴더(`games/<게임>/`, `native/games/<게임>/`)와 지금 플레이하는 레벨의 폴더만 고칠 수 있습니다.
* 에이전트가 할 일을 허락받으려고 대화창에서 사용자를 기다리면, 개발자 창의 프롬프트 위에 "대화창을 확인해 주세요"가 뜹니다(닫아 둔 개발자 창은 다시 열립니다). 승인과 거부는 대화창에서 합니다. 요청을 받은 대화창이 45초 넘게 조용하면 뜨고, 대화창 프로그램의 훅에 `python -m dive.feedback approval`을 걸어 두면 묻는 때에 맞춰 뜹니다.
* 사용자가 적은 버그 리포트 가운데 말은 다르지만 뜻이 같은 것은 연결된 대화창 에이전트가 읽고 가려, 창의 버그 목록에 비슷한 리포트로 보입니다 (대화창이 연결된 동안만).
* DevTool의 "도구" 안은 게임마다 다릅니다. 게임이 `look.json`의 `tools.tabs`에 탭을 두고 부품(값, 막대, 표, 버튼, 슬라이더 등)으로 채웁니다. 버튼은 규칙의 개발용 명령을 보내고(예: Swarm의 "소환", "다음 웨이브"), 내보낸 게임은 그 명령을 받지 않습니다 (`docs/dev/ko/look_json.md`). 부품으로 안 되는 도구(지도, 그래프, 칠하는 격자)는 게임이 직접 그리고 클릭을 명령으로 받습니다 (`docs/dev/ko/tool_screen.md`, 예: Swarm의 "지도"). 탭 줄의 "새 창으로"를 누르면 그 탭이 따로 창이 되고(창을 닫으면 돌아옵니다), 여러 개를 띄워 둘 수 있습니다.
* 에이전트는 커밋하지 않습니다. 게임의 폴더와 레벨을 바꾼 것은 DevTool "AI 대화" 탭의 "AI가 바꾼 것"에서 사용자가 남길지 되돌릴지 정합니다. 그 밖의 것(엔진, 문서)을 바꾼 것은 git으로 봅니다.
* **공용 작업 기록**: 어느 에이전트가 처리했든 창의 요청과 결과가 `$DIVE_HOME/play_feedback/<게임>/worklog.jsonl`에 쌓이고, 손으로 한 것(맞춘 값, 칠한 레벨)도 AI의 작업 옆에 기록됩니다. 대화창 에이전트는 `recent_work`로 읽고, 창 밖에서 고친 것은 `log_work`로 남깁니다. 자동 실행도 최근 기록을 함께 받습니다. 그래서 Claude Code로 하다가 Codex로 바꿔도 맥락이 이어집니다.

Codex는 `.mcp.json` 대신 명령 한 줄로 등록합니다 (경로는 이 저장소의 절대 경로):
```powershell
codex mcp add dive --env DIVE_HOME=C:/path/to/repo -- uv run --directory C:/path/to/repo python -m dive.gateway.server
```
그다음 **저장소 폴더에서** `codex`를 켜고 "delve 게임 창 열어줘"라고 하면 됩니다. 이 등록 하나로 모든 게임을 씁니다.

* 다른 폴더(예: 홈 폴더)에서 켠 Codex는 도구는 부르지만 저장소의 파일을 고치지 못합니다. 그때는 Codex가 고치지 못했다고 창과 대화창에 알리게 되어 있습니다.
* Codex는 도구 호출 하나를 60초에서 끊습니다. 게이트웨이는 접속한 것이 Codex면 창의 요청을 기다리는 한 번을 45초로 줄여 여러 번 나눠 기다리게 합니다(다른 클라이언트가 같은 제한을 두면 서버 항목에 `DIVE_WAIT_S=45`).

* Codex는 게이트웨이의 도구를 부를 때마다 승인을 묻습니다. 사람이 없는 실행(`codex exec`)에서는 물을 수 없어 모두 거절하므로, `~/.codex/config.toml`의 그 서버 항목에 `default_tools_approval_mode = "approve"`를 적어야 합니다.


## 구성

| 경로 | 내용 |
| :--- | :--- |
| `native/dive_core/` | 엔진 코어 (Rust): 세계와 엔티티, 타일 물리, 스냅숏과 해시, 그리기·입력·소리 훅, 규칙 서버 |
| `native/dive_play/` | 게임 창 (Rust, egui/wgpu): `look.json`대로 그리기, 소리, 입력, 메뉴, 개발자 도구, 타임라인, 리뷰 |
| `native/games/<게임>/` | 게임 규칙 (Rust). 규칙의 원본이다 |
| `games/<게임>/` | 게임의 데이터: `look.json`, 레벨, 그림, 소리, `direction.md` |
| `dive/` | Python 쪽: MCP 게이트웨이(`gateway/`), 실행기(`play.py`), 녹화와 재생, 판정식, 창과 AI의 연결(`agent.py`, `feedback.py`, `review.py`, `making.py`) |
| `devtools/` | 새 게임 생성기(`new_game.py`), 모든 게임 확인(`any_game.py`), 내보낸 게임 플레이 확인(`play_games.py`) |
| `tests/` | 테스트. 창을 실제로 띄워 픽셀을 보는 것 포함 |
| `docs/dev/` | 설계와 사용 문서. 한국어판은 `docs/dev/ko/`에 있다 |

게임은 넷이다: `tilerun`(플랫포머), `delve`(탑다운 던전), `swarm`(타일 없는 슈팅), `hop3d`(3D를 담을 수 있는지 본 장난감. 규칙만 있고 창이 없어서 열거나 내보낼 수 없다).

## 검사

```powershell
uv run pytest -q
cargo test --manifest-path native/Cargo.toml --workspace
uv run python devtools/any_game.py        # 어떤 게임을 만들어도 엔진이 동작하는지: 모든 게임과 견본 게임
```

## 라이선스

엔진은 [MIT](LICENSE-MIT) 또는 [Apache-2.0](LICENSE-APACHE) 가운데 쓰는 사람이 고른 것으로 쓸 수 있다. 이 엔진으로 만든 게임에 엔진이 요구하는 것은 없다. 내보낸 게임에 함께 들어가는 다른 소프트웨어의 고지는 내보낼 때 만들어진다([exporting.md](docs/dev/ko/exporting.md)).

