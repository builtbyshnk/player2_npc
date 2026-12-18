# Mindcraft feature roadmap

[Baseline comparison](docs/mindcraft-comparison.md) · [Research paper, sections 3 and 6](https://arxiv.org/pdf/2504.17950)

## 0.6.0 implementation

- [x] Run a goal one action at a time with fresh observations, results, cancellation, a ten-minute deadline, 24 actions and repeated-result detection. Try `/companion say goal mine two oak logs then craft planks and give them to me` with the desktop provider connected.
- [x] Add typed actions for timed following, named players, locating entities and blocks, local block properties and scans, bounded fill and clear, ingredient shortages, furnace unloading, item use, wheat tending, merchant offers and single-payment trades.
- [x] Add three deferred checks per session and deliver messages to other owners' bot histories. Test `/companion say check the furnace in two minutes`. Stop cancels scheduled checks.
- [ ] Verify these tools in both game modes with voice and text. Verify interrupted trades return payments, protected builds stop, and an interrupted goal never resumes after reconnect.

## Remaining parity work

- [ ] Exercise multi-agent cooking, crafting and building scenarios from MineCollab. Add acknowledgements, shared progress and permission-aware delegation.
- [ ] Expand direct recipe shortages into recursive plans, automate furnace placement and allow explicit chest, furnace and bed targets.
- [ ] Add customizable house dimensions, full layer maps for larger scans, irrigation, more crops, selective harvesting and replanting.
- [ ] Add ranged combat, cover, aggression and door-closing modes. Wire idle gaze toggle to the client and test recovery.
- [ ] Integrate visual observations, summarized long-term memory, quiet mode without cancelling jobs and automatic companion restart.
- [ ] Support reusable custom behavior through validated combinations of tools. Keep arbitrary generated code and privileged server commands out of the game process.
- [ ] Verify trading stock, multiple costs, payment ceilings, and output inventory reconciliation in a real village.

# Player 2 as a connected player

The first goal is to see a second named player join a disposable Horizon world, walk to its owner, and place one block from its inventory. Keep the current husk and its saved items intact until the player path passes the same ownership and recovery tests.

## Architecture

- The desktop app keeps voice, chat, Groq and Ollama. Resolve requests into typed skills with bounded parameters. Never execute model-generated Rust, JavaScript or server commands.
- The experimental Rust client in `crates/bot` uses Horizon's protocol at Nightly `7ec3f5b` (26.3, protocol 777). It builds separately so desktop packaging does not pull in the engine. Keep `crates/protocol` for the companion bridge.
- One session owns the socket. Process keep-alives and corrections independently of AI latency. Track loaded chunks, entities, health, hunger, inventory and open menus from server updates. Treat unloaded terrain as unknown.
- One skill runs at a time. Each tick observes state, chooses a small action and waits for confirmation. Return progress, success, failure or cancellation. Stop on disconnect, owner loss or unsafe conditions. Release movement and close menus on cancellation. Reconcile inventory before retrying.
- The mod retains owner pairing and summon controls. Bind owner and companion by distinct authenticated UUIDs. Only the linked owner can issue tasks. Never run both bodies for one companion.

## Milestones

1. **Local login probe (complete).** Use loopback only and a disposable offline test server. Check handshake, identity, compression and login acknowledgement with a mock peer. Pass the acknowledged connection to the configuration phase. An encryption request must stop the probe without credentials.
2. **Visible player (protocol verification).** Complete configuration, negotiate supported packs, handle spawn, teleport acknowledgement, chunk batches and keep-alives. Verify from a second client that the name, player model and held item appear, stay connected for five minutes and disappear on quit. Verify skin separately.
3. **Authenticated session.** Keep production online mode enabled. Use a separate authorized Minecraft profile and normal session authentication, secure credential storage, expiry handling and explicit sign-out. Test duplicate identities, rejected joins and reconnect. If a second account is unacceptable, evaluate engine-native replication separately. SDK fake players alone lack normal network participation.
4. **Survival controls (local follow prototype working).** Implement collision-aware movement at game tick cadence, bounded turning, gravity, jumps, reach, line of sight and server corrections. Use ordinary movement for navigation. While following, allow automatic recall at 128 horizontal blocks or more. Use `/companion tp` for manual recall. Use player actions for mining. Verify the skills below first through deterministic commands, then through text and voice.
5. **Construction.** Convert a house request to a bounded blueprint. Preview footprint and material counts. Check occupied blocks, permissions and access. Schedule supports, walls, doors, roof and lighting. Walk, equip, aim, swing and place one block at a time. Verify block state and inventory changes. Resume from observed blocks after interruption.
6. **Rollout.** Add opt-in player mode. Test two owners, death, dimension changes, restarts and inventory persistence on Windows and Linux. Plan explicit item migration with rollback before retiring the husk.

## Skill order and acceptance tests

| Skill | First passing scenario |
| --- | --- |
| Navigate terrain | Walk around a wall and avoid lava and unsafe drops. Replan after obstruction. |
| Follow a player | Follow the owner's UUID, stop within three blocks and wait when the owner disappears. |
| Place blocks | Select a hotbar slot, aim at a supporting face and verify one legal placement. Report protected areas. |
| Collect blocks | Choose a suitable tool, mine until the server confirms removal and count only collected drops. |
| Craft items | Resolve a recipe, use a table when needed and verify output and ingredients. |
| Manage chests | Open an authorized chest, transfer an exact quantity and close it. Handle full slots without losing items. |
| Smelt materials | Load input and fuel, wait for output and recover it without taking unrelated stacks. |
| Attack enemies | Engage only allowed hostiles within reach, respect cooldown and disengage on low health. |
| Sleep | Find an available bed, handle daytime or nearby monsters and confirm waking. |
| Trade with villagers | Check offers, stock and owner spending limit. Verify both sides of one trade. |

## Verification

The bot is a standalone executable. It connects only to IPv4 loopback. Run the automated tests from the repository root.

```sh
cargo test --manifest-path crates/bot/Cargo.toml
```

For a live check, use a disposable Horizon 26.3 server with a fresh world, bound to `127.0.0.1`, with offline login enabled only for that instance. Keep the production server authenticated. Start these in separate terminals, substituting the test port as needed.

```sh
cargo run --manifest-path crates/bot/Cargo.toml -- 39276 Observer
cargo run --manifest-path crates/bot/Cargo.toml -- 39276 PlayerTwo
```

1. Check `list` in the server console. Both clients should report a loaded spawn. Observer should receive a listed profile and a nearby player entity with the same UUID.
2. In the fresh world, run `give PlayerTwo minecraft:diamond_sword`. Check Observer for a main-hand equipment update. The server supplies the item for this test.
3. After five minutes, run `list` again. Stop PlayerTwo with Ctrl+C. Check that Observer loses the entity and roster entry, then stop Observer and the test server.

### Current evidence

Twelve tests passed against the extracted Horizon `7ec3f5b` source via a temporary path dependency. The manifest's direct Git fetch remains unverified. Tests cover login and refusal paths, configuration, keep-alives, teleport corrections spawn readiness, route safety, obstacle changes, jump motion and target loss.

Follow mode decodes Overworld block states and applies block updates. Full survival physics, authenticated sessions, respawn, server reconfiguration and desktop integration remain outstanding. The headless observer checks replication. A graphical client is still needed to check the rendered skin.

### Live result on 2026-12-17

Horizon Nightly `7ec3f5b` in peaceful survival on `127.0.0.1:39276` logged PlayerTwo in at 15:49:19 as entity 41. Observer received the listed PlayerTwo profile, the matching spawn at (98.5, 142, -37.5) with type 159 (`minecraft:player`) and slot 0 item 1050 (`minecraft:diamond_sword`). IDs were checked against this build's registry. At 15:54:24 both clients were still online. On disconnect at 15:54:29 Observer received both removals and the server listed only Observer. No husk or companion mod was involved in this test.

## Follow mode

Join the disposable local server with a regular client. In a separate terminal, substitute the exact in-game name and the prepared Horizon 26.3 resource directory containing `facts.json` and `cached-collision.nbt`. Use the server's port.

```sh
cargo run --manifest-path crates/bot/Cargo.toml -- 39276 PlayerTwo YourPlayerName /path/to/26.3
```

The two-argument form still joins as an idle observer. This prototype takes the target from the command line, matches its roster profile to an entity UUID and tracks that entity's movement. If it disappears, PlayerTwo stops following and waits for it to return within tracking range. Names on an offline test server are not proof of ownership. Authenticated owner pairing is still required for production.

### Navigation

- The client decodes the 24 sections of each standard Overworld chunk, applies individual and grouped block updates, and discards unloaded columns. Horizon's collision tables classify open space and full blocks. Fluids, hazards, unknown blocks and unsupported partial shapes are excluded.
- Bounded A* searches up to 4,096 discovered positions. Octile distance estimates travel cost on an eight-direction grid. Straight steps cost 10, diagonals 14, descents 20 and jumps 26. Both sides of a diagonal must be clear. A changed target cell or obstructed next step triggers replanning.
- At 20 Hz the controller checks a 0.6 by 1.8 block body, turns by at most 30 degrees per tick and moves up to 0.21 blocks horizontally. It uses initial jump velocity 0.42 and updates vertical velocity with gravity and drag. It accepts server corrections and stops within about 2.25 horizontal blocks on similar footing.
- This version walks and crosses one-block height changes. It cannot swim, use ladders, open doors, sprint across gaps, or traverse arbitrary stairs and slabs. There is no general falling simulation if support suddenly disappears. It waits when no route is available.

### Local movement checks on 2026-12-17

The disposable peaceful survival server used the same Nightly and loopback port as the join test. Console commands positioned test actors and built the course. PlayerTwo moved via normal movement packets between setups. Server position samples and bot logs showed the following.

| Scenario | Result |
| --- | --- |
| Three-block wall | Walked around it and stopped two blocks from Observer. |
| One-block barrier | Rose from Y 161 to a sampled Y 162.25, crossed and returned to Y 161. |
| Wall inserted during walking | Changed the route and passed the end of the wall at X 115.5. |
| Moving target | Observer walked after Guide while PlayerTwo followed Observer, stopping about 2.24 blocks away. |
| Hillside | Climbed from Y 142 to 145 and stopped about 1.41 blocks from Observer. |
| Seven-block opening in the platform | Crossed beside the opening at Z -46.5 without losing height. |
| Target quit and rejoined | Stopped mid-walk, stayed still across server samples, then resumed after Observer returned with a new entity ID. |

These were headless tests. Visual animation and following a human-controlled client still need a graphical check.

## Managed survival milestone

See [PlayerTwo commands](docs/player-bot.md) for the managed bridge. The standalone observer above has no bridge recovery. Update the bot binary and server extension together.

Local headless Horizon tests used a disposable survival world. PlayerTwo mined dirt by hand, selected an iron pickaxe for stone, picked up cobblestone and three loose apples, and transferred individual items in both directions. Cancelling a log break left the block intact. Missing tools and full inventory stopped mining before removal.

With the revised follow policy, a creative owner probe moved 37 blocks horizontally across a wall and 133 blocks up. PlayerTwo stayed on its side for six seconds. `/companion tp` brought it to the platform beneath the owner. A subsequent 260-block move triggered automatic recall. Console positioning simulated flight. Graphical flight and animation checks remain open.

## Personal companions checkpoint

The legacy owner retains PlayerTwo. Additional owners map to distinct offline player logins in companions. Each owner links their own desktop with /companion link and uses their local provider credentials. Both world copies accepted two owners and two bots simultaneously. The headless owners were later disconnected by flight checks.

Remaining work

- Integrate the concurrent desktop and server appearance edits with the tested per-owner server code. Ship a matching desktop build and verify signed skins, nicknames and resets visually.
- Test two simultaneous app links with distinct providers, command isolation, inventory persistence, dismissal and reconnect on both worlds. Verify that one owner cannot control the other bot.
- Review token persistence, revocation and local credential isolation before enabling persistent links.
