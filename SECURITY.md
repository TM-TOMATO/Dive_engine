# Security

## Reporting

Please do not open a public issue for a security problem. Use **Report a vulnerability** on the repository's *Security* tab (GitHub's private advisories). Say what an attacker can do, how to reproduce it, and which version or commit you saw it in. You will get an answer there.

## What the engine trusts, and what it does not

* **A game you build is code you run.** Rules are Rust compiled on your machine and run with your rights. Build only games whose code you trust, as with any source code.
* **An exported game** is one executable. It does not open network connections and does not download anything. It writes only to its own folder for saves, settings and reports (`%APPDATA%/<game>` on Windows, the XDG data folder on Linux, or the folder given with `--home`). It refuses the developer commands of its rules.
* **Bug reports** (`F12`) of an exported game are files on the player's disk. The game sends nothing anywhere; the player decides whether to pass the file on. A report holds the level, seed, inputs, game state, build id, the words the player wrote and the platform's name (the system and the kind of processor, such as `windows-x86_64`); for a game that declares it takes them in, also the outside values (a clock) and typed text. Not the player's name or other data of the machine.
* **While you develop, what you send goes to your AI.** A request or report sent from the developer window, the picture of the game screen and the files you attach go to the coding agent you connected, and so to its service. With AI help turned on (it is off until you turn it on), reports and hunt recordings are also sent to that service to be read.
* **The gateway** (the MCP server an AI agent talks to) speaks over standard input and output with the agent that started it. It opens no listening port. It reads and writes inside `DIVE_HOME` and the repository's game folders, makes copies of the source in a temporary folder, builds into `native/target` (the first build downloads crates from crates.io), and runs the game's Rust code.
* **An AI agent connected to the window** changes files only through its own client's permissions. The automatic fallback (`--fallback claude`) is off unless you ask for it and can change only the game's folders and the folder of the level being played. Nothing is committed for you: a change to the game's folders and levels waits under "Changed by the AI" in the DevTool's AI chat tab to be kept or undone; what an agent changed elsewhere (the engine, documents) is seen with git. **Rust rules written by an automatic run are built and run on this computer as they are, before you decide whether to keep them.** There is no sandbox around that yet (`docs/dev/roadmap.md`, "Not done yet").
* **Files attached to a prompt** are limited in kind and size (pictures, text files up to 200 KB) and are passed to the agent as files, not run.
* **`look.json`, levels and saves** are data. A broken or hostile one gives an error message in its place and must not crash the window or run code; a case where it does is a vulnerability worth reporting.
