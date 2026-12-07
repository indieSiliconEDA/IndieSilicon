# Desktop app guide

The desktop app is a window around the same core the command line uses. Anything it does, you
can do with `indie`. It has no features of its own that the CLI lacks.

> **The look is changing.** The app is being redesigned (a bar of five stages instead of a
> menu of tools). This guide therefore describes what the app does in words and has no
> screenshots. Button names and positions will move. The features should stay.

## How to get it

There is no installer yet. You build and start it from the repository with Rust and Node:

```sh
cd app
npm install
npm run tauri dev
```

The first start compiles the Rust side and takes a few minutes. The app needs the same tools as
the CLI (see [Getting started](getting-started.md)). Its Settings page lets you pick the WSL distro,
the Docker image and extra tool folders, and it passes them to the core the same way the
`INDIE_*` environment variables do.

## What is honestly tested

Most of the app was built and tested without a window: the Rust side against real tools, the
page against simulated backends. The authors have not clicked through every screen in the real
window. The status notes in the repository mark each page that was only tested this way.
If something looks wrong, run the same operation with `indie` to see whether it is the page or
the tool.

## The five stages

The app groups its pages by the stages of a design:

| Stage | What you do there |
|---|---|
| **Design** | Edit RTL. Files tree and tabbed editor with syntax highlighting, live language-server markers (slang-server), hover, go to definition, and format on save (Verible). The AI assistant panel sits on the right. |
| **Verify** | Lint, simulate, run cocotb tests from a test explorer, look at waveforms in an embedded Surfer viewer, and see coverage. Click a signal to jump to its source. |
| **Synthesize** | Run synthesis and see cell statistics. An RTL schematic viewer draws the design and opens the source line of a cell when you click it. |
| **Implement** | The physical flow as a graph, one node per step with live state. Right-click a node to run to it, rerun from it, or skip it. A drawer shows the step log. A form editor changes flow settings and saves them into `indie.toml` without losing your comments. |
| **Analyze** | The signoff page reads a flow run and shows which checks pass (DRC, LVS, timing at every corner, antenna, slew, IR drop) and why one fails. Click a DRC marker or a timing path and KLayout zooms to it. |

Across all stages:

- An Output panel streams the tool output and a Problems list collects diagnostics. Clicking a
  problem opens the file at that line.
- A run history lists past runs and compares two of them.
- A terminal tab runs your own shell. **The AI agent has no access to it.**
- A status bar shows the project, the backends and the last run.
- Light and dark themes.

## The AI assistant

You type a question and the assistant answers, showing every tool it calls. When it proposes a
change to a file, you get a side-by-side diff and Apply or Reject buttons. Nothing is written
until you press Apply. If the file changed in the meantime, the apply is refused.

By default it uses Claude with your own Anthropic API key, which you store in Settings (it goes to the OS keychain
and the page can never read it back). It can also run on a model on your own computer; see below. The assistant has
not been tried with a real model by the authors; see [the agent and MCP security model](concepts/agent-security.md).

### Chat history

Every chat is saved in the project, in `.indie/chats/`, after each answer. That folder has its own `.gitignore`, so
chats are not committed. The history button (the clock next to **Model**) lists them, newest first. Click one to
continue it: it opens in the current tab when that tab is empty, otherwise in a new tab, and the model remembers the
whole conversation. Past edit proposals show as finished tool calls, not as something to apply again. The bin icon
deletes a chat, after asking. **Clear** starts a new chat; the old one stays in the history. On the command line:
`indie chats`, `indie chats show <id>`, `indie chats delete <id>`.

### Which model answers

The top of the AI panel and the status bar ("Assistant: Local qwen2.5-coder:7b") always say which model answers and
whether it is reachable. For a model on this machine the panel says "Runs on this machine. Nothing leaves it."; for
Claude it points to "What will be sent?". Press **Model** (or the status bar item) to open the model picker:

- It shows what is missing and the next step: a link to the Ollama download page (you install it yourself), the
  command that starts Ollama, a model to download, or **Prepare context** for a model whose memory window is too small.
- **Download** shows the licence first (the 3B shows "Qwen-Research licence: non-commercial") and starts only after you
  tick that you accept it. It shows bytes, speed and the free space, can be cancelled, and **Resume** pulls again where
  it stopped. Where the models are stored is shown; to keep them on another drive set `OLLAMA_MODELS` yourself. The app
  never changes it.
- **Use my own endpoint and model** saves an address and a model name in `indie.toml`. An address that is not on your
  computer needs an extra tick with a warning, because your code would leave the machine.

When the local model answers questions about the app, it is given excerpts of these docs and of your latest runs, and
cites them as `[source: page#heading]`. A citation opens the excerpt; **Sources used** at the end of the answer lists
all of them. A citation to a page the assistant was not given is shown as plain text, not as a link.

### Autopilot

In the Design stage, the **Autopilot** button on the left rail opens a tab where you describe a block ("a UART
transmitter, 8N1") or choose your own RTL files. The fixed pipeline runs lint, simulation, formal, synthesis, flow and
signoff and shows each step with its state, attempts and time, and the budgets (steps, repairs, model time, tokens).
The model writes and repairs RTL only. Every batch of files it proposes waits as a card with a diff per file:
**Approve all**, **Reject**, **Review each** (open every diff) or **Decide later**. Nothing is written before you
approve. "Approve all automatically for this run" is off by default, shows a warning, and is recorded in the run.
**Stop** cancels the run. A run that stops (a repair limit, a budget, a failed flow) says what was tried and what to
do next. See [Autopilot](concepts/autopilot.md) and [Local assistant setup](local-assistant.md).

You can also start a run from the assistant chat: type `/autopilot` followed by what to build. The text goes to
Autopilot, not to the chat, and the run uses the chat tab's model. Only a message that starts with `/autopilot` does
this; everything else is a normal chat question.

## Learning PDKs

For ASAP7, Nangate45, GT2N and OSU025 the app shows a "Predictive PDK, not manufacturable"
banner and no tapeout or "manufacturing-ready" controls. See [PDK classes](concepts/pdk-classes.md).

## Known gaps

- The flow page cannot yet start the OpenROAD-flow-scripts engine, and it has no field for a
  custom PDK folder: it needs PDKs installed with `indie pdk install`.
- Files changed outside the editor (by a run or the agent) do not refresh in an open tab until you
  reopen it.
- A menu entry for creating a project is missing in the new stage shell. Use `indie new`.
- The signoff page takes a run folder as text (the default is the latest run).
- Autopilot approves or rejects a whole batch of files, not single files in it ("Review each" opens every diff first).
- A citation opens the excerpt the assistant was given in a dialog; there is no published docs site to open yet.
