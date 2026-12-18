# What can I ask my teammate to do?

Source review of [Mindcraft a678dd2](https://github.com/mindcraft-bots/mindcraft/tree/a678dd2) and Player 2 NPC at `fb78e7c`. This covers the configured PlayerTwo bot on Horizon. The fallback companion has fewer skills. Examples describe intended requests, without a live game test. “No direct command” means the reviewed interface lacks a dedicated action. A model may combine simpler actions, and optional custom code can extend Mindcraft.

**The biggest difference is what happens after the first action.** Player 2 can execute a complete preset house from one order. Mindcraft can keep choosing actions toward a goal. Neither guarantees it can gather everything and finish an arbitrary house from scratch.

## Movement and finding things

| Ask the bot | Mindcraft | Player 2 |
|---|---|---|
| Follow me | `!follow` for a duration. Interruptions can end it | `follow` tracks the owner, with long-distance recall |
| Follow Alex or that cow | Named players or entities, including by ID | Owner only |
| Stay here / stop working | `!stay`, `!stop` | `stay`, `stop` both cancel the order |
| Back up eight blocks | `!moveAway` | `move_away` |
| Scout ahead | Can move away or navigate to a target | `explore` takes a distance, no survey report implied |
| Go to 10 64 -20 | `!goTo` | `go_to` |
| Walk to the nearest furnace, sheep or Alex | `!goTo` resolves targets | No general target selector for navigation. Some jobs find their own targets |
| Save this place as home / go home | Can use remembered coordinates with navigation | `save_place`, `go_to_place` with a named bookmark |
| Dig down four / get to the surface | `!digDown`, `!goToSurface` | `dig_down`, `go_to_surface` |
| What's around us? | `!nearbyBlocks`, `!entities` with entity IDs | `nearby_blocks`, `entities` |
| Where's the closest coal? List the next few deposits | `!locate`, `!describeBlocks` | Nearby summaries and mining search, no equivalent ordered locator |
| Which way does that stair face? Map this room layer by layer | `!blockAt`, `!scanBlocks` with layer maps for up to 2,048 blocks | No block-state or volume query |
| Look at the cow and describe what you see | `!lookAt` can use a vision model | `look_at` aims at the owner, coordinates or matching entity. No screenshot interpretation |

## Building and world interaction

| Ask the bot | Mindcraft | Player 2 |
|---|---|---|
| Place a torch | `!placeHere` for one block | `place` accepts a count |
| Build a spruce house | Can combine placement and fills, no house preset | `build` with structure and material. The template assigns different materials to different parts |
| Build a bridge, tower or staircase | Compose shapes from simpler commands | Dedicated templates below |
| Make a 12×8 floor here / clear this box | `!fillBlocks` between two corners, air clears. Uses manual work or privileged fill in cheat mode | Fixed sizes for templates. No general fill or clear command |
| Start a farm | Tool use and a library helper for tilling and sowing | Farm template makes a 3×3 dirt patch and a torch. No irrigation, sowing or harvest loop |
| Open a door or flip a lever | `!useOn` for item and target interactions | `activate` for supported nearby interactive blocks |
| Use this tool on that entity | `!useOn` supports entities, blocks and untargeted use | No general item-on-target command |
| Sleep in a bed | `!goToBed` can select a bed | `sleep` attempts a nearby bed |
| Make it noon / clear the rain | No dedicated command. Server commands depend on privileges and execution path | `set_time`, `set_weather` via the server |

**Player 2 blueprint catalog.** [The template code](../mod/src/skills.rs) defines nine layouts under eleven names. House, hut and shelter share a 5×5 design with foundation, corner posts, walls, windows, door, roof and light. Tower has a 3×3 footprint with six wall levels. The other choices are a four-block pillar, 5×3 wall, 3×3 platform, six-block bridge, four-step staircase, farm and single torch. Survival builds depend on supplies and suitable terrain. A bridge follows a fixed plan without measuring a ravine.

## Resources, inventory and trading

| Ask the bot | Mindcraft | Player 2 |
|---|---|---|
| Chop six logs / mine four iron ore | `!collectBlocks` | `mine` with tree and vein handling |
| Pick up the drops | Automatic collection and a library helper | `collect_drops` and automatic collection |
| What are you carrying? | `!inventory` | `inventory` and nearby inventory UI |
| Give me 16 stone / give Alex 16 stone | `!givePlayer` targets a named player | `transfer` gives to owner, `give_all` hands over everything |
| Take these logs from my inventory | Can pick up dropped items | `deposit` moves owner items into the bot |
| Throw away the dirt | `!discard` | `discard` |
| Check the chest / store stone / take coal | `!viewChest`, `!putInChest`, `!takeFromChest` can target a specific chest | `view_chest`, `chest` with store or take on a nearby chest |
| What can you make? Craft a pickaxe | `!craftable`, `!craftRecipe` | `craftable`, `craft` with supported recipes and crafting-table handling |
| What are we missing for three pickaxes? | `!getCraftingPlan` calculates ingredients and shortages against inventory | No dedicated missing-materials calculation exposed |
| Smelt four raw iron / empty the furnace | `!smeltItem`, `!clearFurnace` with furnace selection | `smelt` includes output collection. No separate empty-furnace command |
| Show this villager's offers / buy that trade | `!showVillagerTrades`, `!tradeWithVillager` | No direct command |

## Survival, combat and automatic behavior

| Ask the bot | Mindcraft | Player 2 |
|---|---|---|
| How are you doing? | `!stats` | `status` reports vitals, position and activity |
| Eat something / drink this potion | `!consume` selects an item | `eat` selects food automatically |
| Equip a sword / put on your best gear | `!equip` and automatic combat gear selection | `equip` accepts a specific item or best gear |
| Protect me | Follow and combat behaviors can be combined | `defend` is a dedicated owner guard order |
| Attack that zombie / hunt cows | `!attack` by type, ID or player name | `attack` for hostiles, `hunt` for passive mobs, no named-player attack |
| Which automatic behaviors are on? Turn on torch placement | `!modes`, `!setMode` | `modes`, `set_mode` |

Both expose self-preservation, self-defense, fleeing, hunting, collecting items, placing torches, giving others space, idle staring and getting unstuck. **Player 2 caveat:** idle staring and unstuck are stored and reported, but I found no runtime reads of those two switches that gate the behaviors. Mindcraft also exposes aggression, closing doors and cheat mode. Player 2 adds hug arms. Mindcraft's combat library includes ranged attacks, airborne threats, cover and retreat decisions.

## Conversation, goals and controls

| Ask the bot | Mindcraft | Player 2 |
|---|---|---|
| Talk to me / remember our mine is north | Chat with summarized history and memory files | `chat`, explicit `remember` notes, recent history and world context |
| Listen to my voice | Optional speech output. No built-in microphone path found in the reviewed commands | Desktop push-to-talk and click-to-talk, Groq transcription and spoken replies |
| Keep working until you have ten iron / end that goal | `!goal` repeatedly prompts the agent, `!endGoal` ends the loop | `goal`, `end_goal` set and clear context. No automatic next-action loop found |
| Check the furnace in two minutes | `!setTimer` prompts the bot later, up to three timers | No timer command |
| Tell the other bot to bring wood | `!messageBot` to one or all bots | Separate owner sessions, no bot messaging command |
| Clear our conversation | Operator `!clearChat` | `clear_chat` clears recent history |
| Stop talking but keep working / restart yourself | Operator `!stfu`, `!restart` | No equivalent pair. Dismiss and summon control the session |
| Invent a new behavior | `!newAction` can run generated code when explicitly enabled. Off by default | Fixed set of typed actions |

Player 2 also provides `/companion link`, `summon`, `tp`, `say`, `inventory`, `stop`, `hug` and `dismiss`. The desktop app manages pairing, Groq or Ollama, appearance, server connection and updates. Mindcraft offers configurable agent profiles, multiple model providers, translation, multi-bot sessions and browser views for settings, history and conversations.

## Core logic and module map

Paths in the Mindcraft column are relative to [its source directory](https://github.com/mindcraft-bots/mindcraft/tree/a678dd2/src). Player 2 links open this repository.

| Responsibility | Mindcraft | Player 2 |
|---|---|---|
| Receive input and select an action | `agent/agent.js`, `models/prompter.js`, `models/_model_map.js` | [Audio](../crates/desktop/src/audio.rs), [provider and intent schema](../crates/desktop/src/provider.rs), [direct orders and dispatch](../mod/src/server.rs) |
| Transport and sessions | `process/`, `mindcraft/mindserver.js`, `mindcraft/sessions.js`, `agent/connection_handler.js` | [Desktop bridge](../crates/desktop/src/bridge.rs), [server bridge](../mod/src/bridge_server.rs), [protocol](../mod/src/protocol.rs), [bot session](../crates/bot/src/session.rs) |
| Validate commands and resolve targets | [Actions](https://github.com/mindcraft-bots/mindcraft/blob/a678dd2/src/agent/commands/actions.js), [queries](https://github.com/mindcraft-bots/mindcraft/blob/a678dd2/src/agent/commands/queries.js), `agent/commands/target.js` | [Intent validation](../mod/src/protocol.rs), [job parsing and target searches](../mod/src/skills.rs) |
| Run, interrupt and repeat tasks | `agent/action_manager.js`, `agent/self_prompter.js`, `agent/reflexes.js` | [Bot tick and order management](../mod/src/player_bot.rs), [job steps](../mod/src/skills.rs) |
| Observe and remember | `agent/library/world.js`, `agent/library/full_state.js`, `agent/vision/`, `agent/history.js` | [Server snapshots, history and saved places](../mod/src/server.rs), [terrain](../crates/bot/src/terrain.rs) |
| Navigate and manipulate the world | Mineflayer, [skills library](https://github.com/mindcraft-bots/mindcraft/blob/a678dd2/src/agent/library/skills.js), `utils/mcdata.js` | [Following](../crates/bot/src/follow.rs), [mining](../crates/bot/src/mining.rs), [action packets](../crates/bot/src/actions.rs), [server jobs and blueprints](../mod/src/skills.rs) |
| React to danger and idle events | `agent/modes.js`, `agent/combat.js`, `agent/library/mobs.js` | [Mode checks and priorities](../mod/src/player_bot.rs), [combat jobs](../mod/src/skills.rs) |
| Extend and operate the bot | `agent/coder.js`, `agent/library/sandbox.js`, `mindcraft/public/` | [Desktop UI](../crates/desktop/src/main.rs), [Horizon integration](../crates/desktop/src/horizon.rs), [updater](../crates/desktop/src/updater.rs) |

## Suggested Player 2 priorities

1. **Finish a multi-step request.** “Gather wood, craft a chest and bring it to me.” Feed each job result back to a bounded planner. Stop on cancellation, repeated failure or completion and explain blockers.
2. **Resolve targets consistently.** “Follow Alex,” “find the nearest furnace” and “put the iron in the chest beside it” should share one targeting system.
3. **Plan supplies and size builds.** “Tell me what's missing for an 8×6 cabin.” Generate a material list, check inventory and preview the footprint before clearing or placing blocks.
4. **Complete everyday chores.** Add planting and harvesting, delayed checks, furnace unloading and villager trading.
