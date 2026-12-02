# Surfer

`surfer.js` and `surfer_bg.wasm` in this folder are the unmodified WebAssembly build of
[Surfer](https://gitlab.com/surfer-project/surfer), a waveform viewer. They are not committed:
`npm run fetch:surfer` downloads them and checks them against `app/scripts/surfer.lock.json`.

- Version: 0.7.1001495 (the Surfer VS Code extension build, from Open VSX)
- Licence: European Union Public Licence v. 1.2 (EUPL-1.2), text in `LICENSE.txt`
- Source code: https://gitlab.com/surfer-project/surfer

`index.html` in this folder is IndieSilicon's own host page. It loads the two files above and
talks to the app over `postMessage`. Surfer's files are not modified.
