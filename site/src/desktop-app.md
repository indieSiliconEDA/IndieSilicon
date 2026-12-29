# Desktop app guide

The desktop app is a window around the same core the command line uses. Anything it does, you
can do with `indie`. It has no features of its own that the CLI lacks.

## How to get it

On Windows, run the installer (`IndieSilicon-<version>-windows-x64-setup.exe`; see `docs/install.md`).
It is not code-signed, so SmartScreen asks once: *More info*, *Run anyway*. The installer holds the
app and the `indie` command, no tools and no models.

To build it from the repository instead, with Rust and Node:

```sh
cd app
npm install
npm run tauri dev
```

## First start: Set up everything

The setup wizard opens on the first start (later: **File > Set up IndieSilicon**). It checks the computer,
installs the pinned tools (OSS CAD Suite) and, on Windows, turns on WSL2 if needed (one restart).

The **Set up everything** card installs the rest in one go. You choose the drive and tick the PDKs; it
downloads the **engine** (IndieSilicon's own Linux system with OpenROAD, KLayout, Magic and Netgen, about
2.9 GB, about 10 GB installed), checks every part's SHA-256, imports it as its own WSL distro
(`indie-engine-<version>`) under `<drive>\IndieSilicon`, and installs the PDKs you ticked into it. The
download can be cancelled and resumes where it stopped. Your own WSL distros (Ubuntu, `docker-desktop`)
are never used or changed. The WSL2 step saying "done" means only that Windows can run WSL2; the
engine is a separate download. Lint, simulation, formal and synthesis work without the engine; Implement,
signoff and tape-out need it.

The Settings page can still point at another WSL distro, a Docker image or extra tool folders, the same
way the `INDIE_*` environment variables do.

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
| **Design** | Edit RTL. Files tree (right-click: new file or folder, rename, delete, set as design or testbench top) and tabbed editor with syntax highlighting, live language-server markers (slang-server), hover, go to definition, and format on save (Verible). The AI assistant panel sits on the right. |
| **Verify** | Lint, simulate, run cocotb tests from a test explorer, look at waveforms in an embedded Surfer viewer, and see coverage (a coverage run uses Verilator, whatever `[sim]` names). Click a signal to jump to its source. |
| **Synthesize** | Run synthesis and see cell statistics. An RTL schematic viewer draws the design and opens the source line of a cell when you click it; pinch on a touchpad (or Ctrl and the mouse wheel) zooms, and a two-finger swipe (or the mouse wheel) moves the drawing. |
| **Implement** | The physical flow as a graph, one node per step with live state. Right-click a node to run to it, rerun from it, or skip it. A drawer shows the step log. The **PDK** dropdown at the top right sets the project's PDK (`indie pdk use` on the command line) and marks PDKs that are not installed yet. **Layout** (enabled once a flow run finished) opens the chip layout of the newest finished run in the PDK's colours: pinch to zoom, swipe or drag to move, **Fit** to see all of it, **Open in KLayout** for layers and measuring. The **Clock** box in the Tasks list sets the clock the flow times against: pick the clock input of your top module and the period in nanoseconds, or press **Edit indie.toml** to write `[constraints]` yourself (`indie constraints --clock-port clk --period-ns 10` on the command line). A form editor changes flow settings and saves them into `indie.toml` without losing your comments. |
| **Analyze** | The signoff page reads a flow run and shows which checks pass (DRC, LVS, timing at every corner, antenna, slew, IR drop) and why one fails. Click a DRC marker or a timing path and KLayout zooms to it. |

Across all stages:

- An Output panel streams the tool output and a Problems list collects diagnostics. Clicking a
  problem opens the file at that line.
- A run history lists past runs and compares two of them.
- **Run** (F5) on every stage runs that stage's main step; **Lint** sits next to it.
- A terminal tab runs your own shell (pick the shell when you open one). Ctrl+C copies a selection
  (with nothing selected it stops the program); Ctrl+V pastes. **The AI agent has no access to it.**
- A status bar shows the project, the backends and the last run.
- Light and dark themes.

## Physical optimization

With a standard LibreLane project open, select **Implement → Flow → Optimization**.
Preview and authorize a campaign, then review its trial results and differences
from baseline in the same tab. The local worker stays active when Studio closes.
Select a trial to rerun it from a clean state and review its configuration diff
when confirmation finishes. See the [IndieHarness guide](indieharness.md) for
verification setup, checkpoint reuse, and CLI controls.

## The AI assistant

You type a question and the assistant answers, showing every tool it calls. When it proposes a
change to a file, you get a side-by-side diff and Apply or Reject buttons. Nothing is written
until you press Apply. If the file changed in the meantime, the apply is refused.

The model picker has three sections:

- **Local models**: Ollama on your computer, where nothing leaves it (see below).
- **Claude / Codex**: Anthropic Claude or OpenAI Codex with your own API key. Type the model name your account offers,
  paste the key and press **Use Claude** or **Use Codex**; the key is saved first, so a click never leaves the assistant
  without one.
- **Others**: any OpenAI-compatible server (for example Gemini or OpenRouter): an address, a model name and a key.

Choosing a model there also switches the chat you are in to it. When no local model is named, the app uses the best
one you have downloaded; you never have to edit `local_model` by hand.

API keys go to the OS keychain (one per host), and the page can never read them back. See
[the agent and MCP security model](concepts/agent-security.md).

### The chat

The AI panel holds one conversation. The list next to **Send** picks the model for it; **New chat** starts a new, empty one,
and **Chat history** reopens an earlier one in its place. Code blocks in answers have a **Copy** button.

### Chat history

Every chat is saved in the project, in `.indie/chats/`, after each answer. That folder has its own `.gitignore`, so
chats are not committed. The history button (the clock next to **Model**) lists them, newest first. Click one to
continue it: it opens in the current tab when that tab is empty, otherwise in a new tab, and the model remembers the
whole conversation. Past edit proposals show as finished tool calls, not as something to apply again. The bin icon
deletes a chat, after asking. **New chat** starts a new, empty chat (and closes the history); the old one stays in the history. On the command line:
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
- **Other** saves an address, a model name and (if needed) a key, for any OpenAI-compatible server. Models you saved
  are listed first, one click to use again. An address that is not on your computer needs an extra tick with a
  warning, because your code would leave the machine.
- When the local model is downloaded, the app starts Ollama when it starts, and says why not if it cannot.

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

You can also start a run from the assistant chat: type `/autopilot` followed by what to build (type `/` and press
**Tab** to complete the command). The text goes to
Autopilot, not to the chat, and the run uses the chat's model. Only a message that starts with `/autopilot` does
this; everything else is a normal chat question.

## A project stored inside the engine

Open it with **File > Open Engine Project...** or the **Engine files** tile on Home (shown when the machine has an engine).
Type the Linux path (`/home/me/chip`) or the `\\wsl.localhost\<distro>\...` path, or choose **Browse engine files...**, which
starts in the engine user's home. The files are not copied: the Explorer, the editor and every Run work on them in
place, with the tools running in the engine. The Explorer header, the status bar and the Recent designs list show the
distro and the Linux path. The terminal opens a shell in the engine, in the project's directory. Changes made in
the engine by another program may not show until you press **Refresh file tree**: Windows does not reliably report changes on
that share.

## The terminal and the app together

The built-in terminal and the app work on the same files. When `indie.toml` changes outside the app (for example
`indie pdk use`, `indie constraints` or `indie model use` in the terminal), the app reads it again within about two seconds: the PDK, the
flow steps and the model shown follow it. An open editor tab without unsaved edits takes the new text from disk. A tab
with unsaved edits is left alone, and saving it is refused rather than silently undoing the terminal's change.

## Share to community

**Share to community** on the Home page (and after a Tiny Tapeout export) opens a new post in the
project's GitHub Discussions, category "Show and tell", in your browser. The title and text are filled
in from the project: name, top module, language, PDK and the synthesis and timing numbers, never a
file path. Nothing is sent: you edit it and post it with your own GitHub account, or close the page.
`indie share` prints the same address. IndieSilicon has no telemetry; this is the only way it learns
what people build.

## Learning PDKs

For ASAP7, Nangate45, GT2N and OSU025 the app shows a "Predictive PDK, not manufacturable"
banner and no tapeout or "manufacturing-ready" controls. See [PDK classes](concepts/pdk-classes.md).

## Known gaps

- The flow page cannot yet start the OpenROAD-flow-scripts engine, and it has no field for a
  custom PDK folder: it needs PDKs installed with `indie pdk install`.
- Files changed outside the app (by a run or another program) do not refresh in an open tab until you
  reopen it. Assistant edits you approve do refresh.
- The signoff page takes a run folder as text (the default is the latest run).
- Autopilot approves or rejects a whole batch of files, not single files in it ("Review each" opens every diff first).
- A citation opens the excerpt the assistant was given in a dialog; there is no published docs site to open yet.
