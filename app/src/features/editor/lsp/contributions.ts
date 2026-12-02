// Editor features the bare `monaco-editor/editor/editor.api` build does not include. The app
// imports only the API (not `editor.main`, which would bundle every built-in language), so the
// behaviours that language servers feed have to be switched on one by one. Each import below
// registers its contribution as a side effect.
//
//   hover                     the hover widget (slang's type and declaration text)
//   suggestController         the completion widget
//   goToCommands, link        F12, Ctrl+click and peek for "go to definition"
//   formatActions             "Format Document" (Shift+Alt+F and the context menu)
//   gotoError                 F8 / Shift+F8 through the markers
//
// Tests never import this module (Monaco does not run in jsdom).

import "monaco-editor/editor/contrib/hover/browser/hoverContribution.js";
import "monaco-editor/editor/contrib/suggest/browser/suggestController.js";
import "monaco-editor/editor/contrib/gotoSymbol/browser/goToCommands.js";
import "monaco-editor/editor/contrib/gotoSymbol/browser/link/goToDefinitionAtPosition.js";
import "monaco-editor/editor/contrib/format/browser/formatActions.js";
import "monaco-editor/editor/contrib/gotoError/browser/gotoError.js";
