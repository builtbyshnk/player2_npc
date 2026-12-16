# Player 2 NPC

**Your AI teammate in Horizon.** Summon a companion on a dedicated Horizon server and talk to it naturally—by voice or text. Ask it to follow you, defend you from mobs, pick up items, or bring you what you need.

> **No client mods required.** Only the server runs the mod—just download the desktop app for Windows or Linux and play using Official Horizon or Horizon Free.

---

## Features

- **Natural Voice & Text Control** — Speak using Push-to-Talk or Click-to-Talk, or type commands directly in-game.
- **Combat & Protection** — Ask your companion to *"defend me"* or *"take care of that zombie"* while looking at a target.
- **Smart Inventory & Delivery** — Throw items nearby to let it collect them, check what it's carrying, or request specific items and quantities.
- **Flexible AI (Cloud or Local)** — Use **Groq** for fast cloud AI and voice, or run **Ollama** locally on your own machine for private, offline text.
- **Secure by Default** — API keys are stored safely in your system's native credential manager (Windows Credential Manager or Linux Secret Service).

---

## Get Started

### 1. Download the App
Grab the latest release from [GitHub Releases](https://github.com/builtbyshnk/player2_npc/releases/latest):

- **Windows:** Download and run `Player2NPC-Setup-x64.exe`.
- **Linux:** Download `Player2NPC-linux-x86_64.AppImage`, make it executable (`chmod +x Player2NPC-linux-x86_64.AppImage`), and launch it.

### 2. Set Up AI
On the **Quick Setup** screen, choose how you want to power your companion:

- **Groq (Cloud + Voice):** Click **Get free Groq key**, paste your key, and click **Save & Test AI**. *(Required for voice transcription and spoken replies.)*
- **Ollama (Local Text):** Start [Ollama](https://ollama.com/) on your machine—Player 2 NPC detects it automatically and lets you download `qwen3:4b` in one click. *(You can also pair Ollama text with Groq voice.)*

### 3. Join & Link
1. Open **Official Horizon** or **Horizon Free** and join your dedicated Horizon server.
2. Run `/companion link` in-game to get your **6-letter code**.
3. In the **Player 2 NPC** app, enter your server address (default port `25575`) and the 6-letter code, then click **Connect**.

### 4. Summon & Talk
Run `/companion summon` in-game, then click **Click to Talk** in the app (or hold your Push-to-Talk key) and speak to your companion.

---

## What You Can Ask

- *"Follow me"* / *"Stay here"*
- *"Defend me"* / *"Take care of that zombie"* (while looking at a mob)
- *"What are you carrying?"*
- *"Give me everything"* / *"Give me 16 torches"*

---

## In-Game Commands

| Command | Description |
| :--- | :--- |
| `/companion link` | Generates a 6-letter code to pair with the desktop app. |
| `/companion summon` | Summons your companion for the current session. |
| `/companion say <message>` | Sends a text message or order directly to your companion. |
| `/companion inventory` | Opens your companion's inventory when standing nearby. |
| `/companion stop` | Stops the current action and cancels any pending order. |
| `/companion dismiss` | Puts away your companion while keeping its inventory. |

---

## Hosting & Development

- **Server Admins:** See the [Dedicated Host & Verification Guide](docs/hosting.md) for server setup and deployment instructions.
- **License:** [GPL-3.0-only](LICENSE)
