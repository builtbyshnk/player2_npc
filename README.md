# Player 2 NPC

An AI teammate you can summon on a dedicated Horizon server and talk to in natural language. Ask it to follow or stay, defend you against nearby hostile mobs, collect items you throw near it, report or return its inventory, and create requested items. The Windows and Linux desktop app handles AI and push-to-talk.

**Release status** — `v0.1.0` requires a successful native engine export and a two-player gameplay test. Use the source build instructions below for development.

## Set up as a player

1. Install [Horizon Launcher](https://playhorizon.dev/) and a Horizon instance on `nightly-2026-12-13-7ec3f5b`. Get the address of a dedicated Horizon server whose operator has installed the matching mod.
2. Build the mod as described below and install `mod/target/horizon-mod/player2_npc.hmod` in your Horizon instance’s native mods folder. Enable it in Horizon Launcher, review the native-code dialog, build the mod, and launch the instance. Open **Player 2 NPC** and use **Find instances** to check your Horizon version.
3. Pick **Groq** and enter your own API key, or start [Ollama](https://ollama.com/) locally and run `ollama pull qwen3:4b`. Click **Save and test** and keep the app open while playing.
4. In game, run `/companion summon`. Stand nearby, open `/companion inventory`, and move at least ten cobblestone into the companion’s inventory.
5. Close the menu and enter `/companion say Can you give me 10 cobblestone?` With room in your inventory, expect ten cobblestone and the reply “Transferred 10 of 10 requested cobblestone.”

For voice, select your microphone, turn on **Push-to-talk**, and save again. Hold the key while speaking and release it to send the request. Groq voice can also be used with Ollama text.

| Command | What it does |
| --- | --- |
| `/companion summon` | Summons your companion for the session. |
| `/companion say <message>` | Sends a private message or order to your companion. |
| `/companion inventory` | Opens your companion’s inventory when you stand nearby. |
| `/companion stop` | Stops the current action and cancels any pending order. |
| `/companion dismiss` | Puts away the companion and keeps its inventory. |

Throw items close to the companion to let it collect them, or use `/companion inventory`. Ask “what are you carrying?” to list its inventory, “give me everything” to retrieve it, or request a specific item and count. If it does not carry enough, it creates the missing items, including in Survival. It reports how many came from its inventory and how many were created. Ask “defend me” to follow and attack nearby hostile mobs targeting you or that recently attacked you. You can also ask it to “take care of that zombie” while looking at one. The first release targets dedicated Horizon servers. Single-player and LAN are planned separately.

Groq processes cloud prompts and, if enabled, voice recordings and spoken replies. Ollama text runs on your machine. The app stores Groq keys in Windows Credential Manager or Linux Secret Service. On Linux, use a desktop session with a running Secret Service provider to save a Groq key.

## Project direction

The first gameplay milestone is a complete in-game handoff on a dedicated Horizon server. The desktop app turns the request into an item and quantity. The server transfers what the companion carries and the player can accept, then reports the actual result. The same flow should handle insufficient stock and a full player inventory.

The desktop UI uses [GPUI](https://github.com/zed-industries/gpui) and [GPUI Kit](https://gpui-kit.com/docs/). [Player2NPC](https://github.com/Goodbird-git/Player2NPC) and [PlayerEngine](https://github.com/Goodbird-git/PlayerEngine) are gameplay references for the AI teammate. This implementation targets the Horizon mod SDK.

## Develop

```sh
cargo test --workspace --locked
cargo run --locked -p player2_npc
```

On Linux, the desktop app automatically makes its local connection available to both standard Horizon and Horizon Free when the latter is installed; no `XDG_CONFIG_HOME` override is needed. The app keeps its settings in the configuration directory of the environment in which it was started.

On Ubuntu, install the native build packages listed in the GitHub Actions workflow. The client mod shares its wire types with the desktop through `player2_npc_protocol`.

The mod pins the exact Horizon commit recorded in `mod/horizon-mod.toml`. Install the matching `cargo-horizon-mod` tool and build from the mod directory.

```sh
cargo install --locked --git https://github.com/horizon-rust/horizon --rev 7ec3f5b46c2cd06bff377e8080bffef3e7edff19 cargo-horizon-mod
cd mod
cargo horizon-mod check
cargo horizon-mod build
```

See the [dedicated host and verification guide](docs/hosting.md) for deployment and the release checks. Player 2 NPC is an independent mod. Its source is GPL-3.0-only.
