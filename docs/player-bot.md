# PlayerTwo follow and survival skills

This experimental server extension is for a dedicated **offline, whitelisted Horizon 26.3 test server** running in a Linux container. Each configured owner has a separate bot and inventory. Keep login names stable to preserve saved inventories. Other allowed players keep the original companion. It does not migrate or expose the husk inventory. Offline usernames do not authenticate Minecraft accounts. Keep existing online-mode servers authenticated.

## In the game

1. Join as the configured owner. Stand in the Overworld near open, dry ground with a solid floor.
2. Run `/companion summon`. The server starts a separate PlayerTwo connection and places it nearby. Repeating the command recalls it.
3. Walk away to test following. Use `/companion stop` to wait, `/companion say follow me` to resume, and `/companion dismiss` to disconnect it. These commands work without the desktop app.
4. For desktop voice and chat, run `/companion link`. Select manual player entry, enter the six-character code in the username field within two minutes, and connect to the correct server bridge. A username alone cannot link this owner. Link separately for each server.

PlayerTwo walks, jumps one block and routes around obstacles. Flight altitude and time spent stuck do not trigger teleportation. While following, PlayerTwo automatically recalls only at a horizontal separation of 128 blocks or more, with a 15-second cooldown after a successful automatic recall. Use `/companion tp` to bring an active PlayerTwo to safe ground near you and resume following. Stop disables automatic recall. If no suitable landing is available, move to open ground. Owner logout, death or dimension change ends the session.

## Working with resources

Stay within eight blocks for inventory access. Put tools in PlayerTwo's hotbar. Use a clear test area because mining targets the nearest visible matching block and can damage structures.

| Command | Result |
| --- | --- |
| `/companion inventory` | Open PlayerTwo's 36 slots. |
| `/companion say inventory` | Read a summary in chat. |
| `/companion say status` | Report health, food, active mode, game mode, and coordinates. |
| `/companion say deposit iron_pickaxe 1` | Hand PlayerTwo one pickaxe. |
| `/companion say mine stone 4` | Break up to 16 matching blocks with vein/tree continuity and collect drops. |
| `/companion say build house` | Build a multi-material house (foundation, log corners, walls, glass windows, door, roof, torch). |
| `/companion say craft wooden_pickaxe 1` | Craft items with two-pass intermediate expansion and automatic crafting table placement. |
| `/companion say smelt raw_iron 4` | Smelt ores or food in a nearby furnace/smoker/blast furnace. |
| `/companion say view chest` | Inspect contents of a nearby chest or barrel. |
| `/companion say collect drops` | Walk to nearby loose items. |
| `/companion say give dirt 1` | Take one dirt from PlayerTwo. |
| `/companion say give all` | Return items that fit in your inventory. |
| `/companion say equip` | Auto-equip best armor and weapons from inventory. |
| `/companion say defend` | Actively guard the owner from nearby hostile mobs. |
| `/companion say modes` | Show active autonomous `BotModes`. |
| `/companion say remember <note>` | Save a persistent memory note in `player2-memory.json`. |
| `/companion say save place <name>` | Bookmark current coordinates for later navigation (`goto place <name>`). |
| `/companion stop` | Cancel the job and wait. |

Mining accepts 1–16 blocks via chat shortcuts (up to 32 via AI intent), prioritizes connected blocks in the same vein or tree trunk, and matches wood/ore/deepslate families. Building syncs with the owner's game mode (`Creative` equips blocks on demand; `Survival` uses inventory items and skips optional details if unavailable). Autonomous `BotModes` (`self_defense`, `self_preservation`, `cowardice`, `hunting`, `item_collecting`, `torch_placing`, `elbow_room`, `idle_staring`, `unstuck`) run in the background with cooldowns and hazard escape reflexes. Stay within job range (`8` blocks for inventory transfers, `24–48` blocks for movement/building/combat).

## Installation

Build the native server export as described in [hosting.md](hosting.md). Compile the separate client with `cargo build --release --manifest-path crates/bot/Cargo.toml` on a system compatible with the server container's libc. Place the executable at `/data/player2-bot` with execute permission. Supply a read-only configuration at `/data/player2-bot.json` before starting the engine.

```json
{
  "owner": "ExamplePlayer",
  "companions": {"SecondOwner": "SecondBot"},
  "port": 25565,
  "resources": "/opt/horizon/.local/horizon-client/26.3",
  "executable": "/data/player2-bot"
}
```

Use the internal game port. The bot connects only to loopback. The resources directory must contain the matching `facts.json` and `cached-collision.nbt`. The owner must match the canonical name and be allowed by the existing companion policy. Reserve a free player slot and leave PlayerTwo off the whitelist. The mod adds the name during login, checks the joined connection's loopback address and removes the temporary entry. Check for a stale entry after an unclean shutdown before retrying. Never give PlayerTwo operator privileges.

Test on a copy of the world first. Back up the server and retain its current engine. When the server is empty, switch the engine path to the tested export and restart. To roll back, dismiss the bot, verify that its temporary whitelist entry is gone, and restore the previous engine path while empty. Remove the optional configuration before running the new engine in husk-only mode.
