# Player 2 NPC

An AI teammate you can summon on a dedicated Horizon server and talk to in natural language. Ask it to follow or stay, help with a nearby hostile mob, or hand over items from its inventory. The Windows and Linux desktop app handles AI and push-to-talk.

**Release status** — `v0.1.0` requires a successful native engine export and a two-player gameplay test. Use the source build instructions below for development.

## Set up as a player

1. Install [Horizon Launcher](https://playhorizon.dev/) and a Horizon instance on `nightly-2026-11-22-f1bb66f`. Get the address of a dedicated Horizon server whose operator has installed the matching mod.
2. Open **Player 2 NPC** and use **Find instances** to check your Horizon version. In Horizon Launcher, select that instance and use **Add from GitHub** in Mods with `https://github.com/builtbyshnk/player2_npc`. Review the native-code dialog, build the mod, and launch the instance. The launcher uses the latest release when one exists and the default branch during development. Building requires the pinned SDK.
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

The companion reports how many items actually moved. You can also try “follow me” or ask it to “take care of that zombie” while looking at one. The first release targets dedicated Horizon servers. Single-player and LAN are planned separately.

Groq processes cloud prompts and, if enabled, voice recordings and spoken replies. Ollama text runs on your machine. The app stores Groq keys in Windows Credential Manager or Linux Secret Service. On Linux, use a desktop session with a running Secret Service provider to save a Groq key.

## Project direction

The first gameplay milestone is a complete in-game handoff on a dedicated Horizon server. The desktop app turns the request into an item and quantity. The server transfers what the companion carries and the player can accept, then reports the actual result. The same flow should handle insufficient stock and a full player inventory.

The desktop UI uses [GPUI](https://github.com/zed-industries/gpui) and [GPUI Kit](https://gpui-kit.com/docs/). [Player2NPC](https://github.com/Goodbird-git/Player2NPC) and [PlayerEngine](https://github.com/Goodbird-git/PlayerEngine) are gameplay references for the AI teammate. This implementation targets the Horizon mod SDK.

## Develop

```sh
cargo test --workspace --locked
cargo run --locked -p horizon-companion
```

On Ubuntu, install the native build packages listed in the GitHub Actions workflow. The client mod shares its wire types with the desktop through `companion-protocol`.

The mod pins the exact Horizon commit recorded in `mod/horizon-mod.toml`. Install the matching `cargo-horizon-mod` tool and build from the mod directory.

```sh
cargo install --locked --git https://github.com/horizon-rust/horizon --rev f1bb66f353cf67f2aa4665293fc75c8d91186fc7 cargo-horizon-mod
cd mod
cargo horizon-mod check
cargo horizon-mod build
```

See the [dedicated host and verification guide](docs/hosting.md) for deployment and the release checks. Player 2 NPC is an independent mod. Its source is GPL-3.0-only.
