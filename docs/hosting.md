# Host Player 2 NPC

Use a dedicated Horizon server on the exact Nightly shown in the release notes. Use Minecraft account checks (`online_mode = true`) so a player’s saved companion and items belong to their authenticated UUID. Start on a copy of the world and keep the previous engine available for rollback.

1. Use Horizon Launcher to install and prepare the pinned build on the same OS and architecture as the server. The first supported target is `nightly-2026-12-13-7ec3f5b`.
2. Extract the native mod package into a fresh directory containing `horizon-mod.toml`, `Cargo.toml`, and `src/`. Review the native source and build the export. Keep any existing native mods together in the build input directory if the server already needs them.

   ```sh
   horizon-launcher native-build /path/to/extracted-mod --server-output /path/to/companion-engine --version nightly-2026-12-13-7ec3f5b --trust-native-code
   ```

3. Back up your server and record its current `engine.path`. Set the new path to the engine binary printed by the export. Use an absolute path and the `.exe` suffix on Windows when present.

   ```sh
   horizon-server --dir /path/to/server backup
   horizon-server --dir /path/to/server config set engine.path=/path/to/companion-engine/horizon-engine
   horizon-server --dir /path/to/server restart
   ```

4. Give players the matching desktop app release link. The native mod declares `side = "server"`, so players can join with Official Horizon or Horizon Free without installing the mod on their client, run `/companion link` in-game to get a 6-letter code, and connect their desktop app to your server's bridge port (default TCP `25575`, configurable via `PLAYER2_BRIDGE_ADDR`, or a `wss://` TLS reverse proxy). Operators can use `/companion assign <player>` and `/companion disable <player>` for online players. Assign also re-enables a disabled companion and retains its items. See [PlayerTwo setup](player-bot.md) to enable the optional autonomous player bot (`/data/player2-bot`).

To roll back, stop the server and restore its previous engine configuration. Restore the pre-install world backup if the previous engine cannot open the world with the mod’s registry data. The [Horizon hosting reference](https://github.com/horizon-rust/horizon/blob/main/docs/hosting.md#native-server-export) documents how native engine paths interact with server updates.

## Verify a release

Use an isolated dedicated world and two distinct online-mode accounts with matching mod packages. Check the same build on a supported Windows and Linux client before tagging it.

- Both players can summon, see, and command their own humanoid companion. A player cannot use the other companion’s inventory or send it orders. Verify assign and disable as an operator and verify that a regular player cannot use either command.
- Try follow through doorways and around terrain, stay, and immediate stop. With multiple nearby zombies, a request without a clear target must ask for clarification. Aim at one and verify that the companion reaches and attacks it. Verify that requests to attack players or passive animals never change their health.
- Deposit twelve cobblestone using `/companion inventory`. Ask `/companion say Can you give me 10 cobblestone?` twice. Confirm that the player receives ten on the first request and two on the second, with both counts reported in chat.
- Deposit named or enchanted swords in one companion. Request ten with fewer in stock and again with a full player inventory. Check totals and item components after deposits, withdrawals, disconnection, dimension changes, companion death, and restarting the server.
- Test a delayed provider response during `/companion stop`, disconnection, and dismissal. Confirm that old replies never start a new action. Test Groq and Ollama text with real credentials and a local model respectively.
- Verify voice capture and owner-only replies. Check push-to-talk release, focus loss, mute, missing devices, and a modded client connected to a server without this mod. Confirm that microphone audio goes directly from the desktop app to Groq when voice is enabled.
- Smoke-test the Windows installer and Linux AppImage on clean user profiles. Confirm native trust and instance selection occur in Horizon Launcher.

The GitHub tag workflow builds and drafts the release only after the SDK package job and both platform jobs succeed. Publish the draft after these gameplay checks pass.

## Current verification status

The native mod compiles against the pinned Horizon source. A disposable Windows world using a source-built engine verified companion rendering and inventory deposits, restart recovery, and withdrawals. The test explicitly enabled the mod in an integrated world to exercise those paths. A Launcher export and a two-player online-mode test are still required.

On Linux, a source-built client and dedicated server at the pinned commit verified the cobblestone handoff with the GPUI Kit desktop app and Qwen3 4B through an Ollama-compatible local endpoint. A single player summoned the companion, deposited twelve cobblestone, and received ten on the first request and two on the second. The client inventory and in-game replies agreed.

A Launcher server export for Nightly `7ec3f5b` started copies of both Katy worlds and registered the companion commands. A two-player online-mode test and clean-platform packaging checks are still required.
