# Local assistant setup

The assistant can run on your own computer, with no account and no API key. Your code never leaves
the machine. The model is not part of the installer: it is a separate download that you start
yourself. Nothing is downloaded or installed until you ask for it.

It needs two things: **Ollama** (a free program that runs models) and **a model** that Ollama has.

## Check where you are

```sh
indie model status
```

The answer is one of these states, each with the next step in plain words.

| State | Meaning | What to do |
|---|---|---|
| `ollama_missing` | Ollama is not installed. | Install it from <https://ollama.com/download>. IndieSilicon never installs it for you. |
| `ollama_not_running` | Ollama is installed but not running. | Open Ollama from the Start menu or Applications, or run `ollama serve`. |
| `model_missing` | Ollama has no model that fits the project's settings. | Pull the suggested model (below). |
| `model_needs_context` | The model's memory window is too small for the assistant's tools. | Run `indie model prepare <model>` (below). |
| `ready` | Everything works. | Use the assistant. |
| `endpoint_not_allowed` | The configured address is not on this machine. | Use a local address, or read the privacy note under [Own endpoint](#your-own-endpoint-or-gguf-file). |

`status` also shows where Ollama keeps its models (`OLLAMA_MODELS`, or `~/.ollama/models`) and how much
disk space is free there. Models are large: keep the store on a drive with room (never your system
drive if it is small).

## Pick a model

```sh
indie model recommend     # looks at your RAM and GPU
indie model catalog       # every size, with download size and licence
```

The suggestion is always a model under the Apache-2.0 licence: the 7B for a machine with about 16 GB of RAM
or a GPU with 8 GB, the 1.5B otherwise. Larger sizes are listed if your machine can take them.

### Licence labels

Each model shows its licence before you download it. Models under Apache-2.0 can be used for
anything. The **Qwen2.5-Coder 3B** is under the *Qwen Research licence: non-commercial*. It is fine for
learning and personal projects, and the picker marks it so. It is never suggested by default.
Read the licence at the link `catalog` prints. The catalog records where and when each licence was read.

## Download

```sh
indie model pull qwen2.5-coder:7b --accept-licence Apache-2.0
```

`--accept-licence` must name the model's licence id exactly as `catalog` shows it. Without it, the
command prints the licence link and downloads nothing. Before it starts, `pull` checks that the Ollama store has the
download size plus 10% free, and tells you if not. It shows progress and speed. Press Ctrl+C to cancel; run
the same command again to resume (Ollama keeps the finished parts).

## Memory window (context)

Ollama's default window is 4096 tokens, and its OpenAI-compatible `/v1` endpoint cannot change it. The assistant sends
about 5000 tokens of tool descriptions, so IndieSilicon talks to Ollama through its native `/api/chat` and asks for a
16384-token window on every request. Nothing needs to be prepared. Change it with `local_num_ctx` under `[agent]` in
`indie.toml` or the environment variable `INDIE_LOCAL_NUM_CTX` (a bigger window uses more memory). Other
OpenAI-compatible servers (llama-server) are spoken to over `/v1`; give those their window when you start them.

`indie model status` shows the window it asked for (`requested`). If you lower `local_num_ctx` below 16384 it falls back to
what it can see of the server, and two fixes remain for that case:

- `indie model prepare qwen2.5-coder:7b` creates a copy named `qwen2.5-coder:7b-indie` with a 16384-token window and
  writes it as `local_model` in `indie.toml`. The weights are shared, so it takes almost no disk space. The original stays.
- Or set the environment variable `OLLAMA_CONTEXT_LENGTH=16384` and restart Ollama. This affects every model.

## Your own endpoint or GGUF file

```sh
indie model use --endpoint http://127.0.0.1:8080 --model my-model
```

writes `local_base_url` and `local_model` under `[agent]` in `indie.toml` (comments are kept). It works with any
OpenAI-compatible server on this machine, such as llama.cpp's `llama-server`. The address must be on your computer; a remote server
is refused unless you set `allow_remote = true` by hand, because your code would be sent to it.

To use a GGUF file you already have, add it to Ollama with a `Modelfile` containing `FROM /path/to/file.gguf`, then run
`ollama create my-model -f Modelfile`. IndieSilicon does not handle model files itself.

Everything above is also available with `--json` for scripts. The desktop app shows the same steps in its model picker
(the **Model** button in the AI panel, or "Assistant: ..." in the status bar): status, next step, download with
progress, **Prepare context** and the own-endpoint form. Each of those is a button you press; nothing starts by itself.
See [the desktop app guide](desktop-app.md).
