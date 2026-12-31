# Player 2 NPC

**Your autonomous AI teammate in Horizon.** Summon a companion on a dedicated Horizon server and command it naturally by voice or text—complete with Mindcraft-inspired autonomous skills, persistent memory, multi-material building, combat self-defense, and live custom name & skin patching.

---

## Features

- **Natural Voice & Text Control** — Speak using Push-to-Talk or Click-to-Talk, or type commands directly in-game via `/companion say`.
- **PlayerTwo Autonomous Bot** — Joins as a real player teammate synced to your game mode (Creative infinite blocks or Survival), with A* terrain navigation, water swimming, eye-level idle gaze, and live custom name & skin updates from the desktop app.
- **Mining, Crafting & Storage** — Vein- and tree-aware mining (`mine`), drop collection (`collect_drops`), multi-step 2x2 crafting with automatic crafting table placement (`craft`), furnace smelting (`smelt`), chest inspection & transfers (`view_chest`, `chest`), and item handoffs (`transfer`, `deposit`, `give_all`, `discard`).
- **Multi-Material Architectural Building** — Builds houses, huts, shelters, towers, farms, bridges, walls, staircases, platforms, pillars, and torches (`build`, `place`) using structured material roles (stone foundations, log corner pillars, plank walls, glass windows, wooden doors, sloped roofs, and interior torches).
- **Combat, Self-Defense & Autonomous Modes** — Automatic retaliation against attackers (`self_defense`), owner guarding (`defend`), mob hunting (`attack`, `hunt`), hazard escape & auto-eating (`self_preservation`), plus toggleable `BotModes` (`cowardice`, `item_collecting`, `torch_placing`, `elbow_room`, `idle_staring`, `unstuck`) and active `goal` tracking.
- **Persistent Memory & World Awareness** — Remembers facts (`remember`), bookmarks named coordinates (`save_place` / `go_to_place`), keeps rolling conversation history, and sees owner name/health, held item, game mode, inventory, biome, weather, time of day, nearby blocks, and nearby entities.
- **Flexible AI & Seamless Connection** — Auto-connects to **Groq** (fast cloud AI + voice) or local **Ollama**, supports direct TCP and `wss://` TLS server bridges with saved session tokens, and stores API keys in your OS native credential manager.

---

## Get Started

### 1. Download the App
Grab the latest release from [GitHub Releases](https://github.com/builtbyshnk/player2_npc/releases/latest):

- **Windows:** Download and run `Player2NPC-Setup-x64.exe`.
- **Linux:** Download `Player2NPC-linux-x86_64.AppImage`, make it executable (`chmod +x Player2NPC-linux-x86_64.AppImage`), and launch it.

### 2. Set Up AI
On the **Quick Setup** screen, choose how you want to power your companion:

- **Groq (Cloud + Voice):** Click **Get free Groq key**, paste your key, and click **Save & Test AI**. *(Required for voice transcription and spoken replies; auto-connects on launch when saved.)*
- **Ollama (Local Text):** Start [Ollama](https://ollama.com/) on your machine—Player 2 NPC detects it automatically and lets you download `qwen3:4b` in one click. *(You can also pair Ollama text with Groq voice.)*

### 3. Join & Link
1. Open **Official Horizon** or **Horizon Free** and join your dedicated Horizon server (no client mod install required).
2. Run `/companion link` in-game to get your **6-letter code**.
3. In the **Player 2 NPC** app, enter your server bridge address (e.g. `wss://your-server.example` or `host:25575`) and the 6-letter code, then click **Connect**.

### 4. Summon & Talk
Run `/companion summon` in-game, then click **Click to Talk** in the app (or hold your Push-to-Talk key), or type `/companion say <message>` in-game.

---

## What You Can Ask

- **Movement & Navigation:** *"Follow me"*, *"Stay here"*, *"Move away 8 blocks"*, *"Explore 16 blocks"*, *"Go to 10 64 -20"*, *"Dig down 4"*, *"Go to surface"*
- **Building & World:** *"Build a house"*, *"Build a spruce tower"*, *"Place a torch"*, *"Open that door"*, *"Make it day and clear the weather"*
- **Gathering & Crafting:** *"Chop 6 oak logs"*, *"Mine 4 iron ore"*, *"Craft a wooden pickaxe"*, *"Smelt 4 raw iron"*, *"What can you craft?"*, *"Check that chest"*
- **Inventory & Combat:** *"What are you carrying?"*, *"Give me 16 cobblestone"*, *"Equip your best gear"*, *"Defend me"*, *"Attack that zombie"*, *"Hunt cows for food"*
- **Memory & Modes:** *"Remember that our iron mine is north"*, *"Save this place as home"*, *"Go back to home"*, *"Turn on torch placing mode"*, *"Set goal to gather 10 iron"*

---

## In-Game Commands

| Command | Description |
| :--- | :--- |
| `/companion link` | Generates a 6-letter code to pair with the desktop app. |
| `/companion summon` | Summons your companion (or `PlayerTwo` bot when configured). |
| `/companion tp` | Teleports an active `PlayerTwo` bot to safe ground near you. |
| `/companion say <message>` | Sends a text message or skill order directly to your companion. |
| `/companion inventory` | Opens your companion's inventory when standing nearby. |
| `/companion stop` | Stops the current action and cancels any pending order. |
| `/companion hug` | Toggles hug-arms mode for `PlayerTwo`. |
| `/companion dismiss` | Disconnects/puts away your companion while keeping its inventory and memory. |

---

## Hosting & Development

- **Server Admins:** See the [Dedicated Host & Verification Guide](docs/hosting.md) and [PlayerTwo Bot Guide](docs/player-bot.md) for setup and deployment instructions.
- **License:** [GPL-3.0-only](LICENSE)

## Contributor checks

Install Rust via rustup and run `git config --local core.hooksPath .githooks` once per clone. The pre-commit hook checks staged whitespace and Rust formatting. The pre-push hook runs formatting, Clippy correctness lints, and tests when pushing the current commit from a clean checkout. Use Bash on Linux or Git Bash on Windows.

Run `bash scripts/check.sh` for the full local suite, or pass `fmt`, `desktop`, or `bot` for a smaller check. Run `bash scripts/test-hooks.sh` to exercise the Git hook in a temporary repository. Ubuntu build dependencies are listed in the Rust quality workflow.

GitHub Actions runs desktop checks and builds installers on Windows and Ubuntu, exercises the NSIS install, reinstall, and uninstall path, runs the extracted AppImage headlessly, and builds and checks the Horizon mod against its pinned SDK. A `vX.Y.Z` tag must match the desktop and mod manifest versions before the workflow can publish the checked artifacts.

To reproduce packaging locally, build the desktop with `cargo build --locked --release -p player2_npc` and create `mod/target/horizon-mod/player2_npc.hmod` with the Horizon CLI revision listed in `mod/horizon-mod.toml`. Run `bash scripts/package-linux.sh X.Y.Z` on Linux or `./scripts/package-windows.ps1 -Version X.Y.Z` with NSIS installed on Windows. CI runs the Windows smoke test on a fresh user profile.
