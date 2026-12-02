import type * as Monaco from "monaco-editor";

/**
 * Monarch tokenizer for Verilog/SystemVerilog. Monaco doesn't ship these languages
 * built in, and full TextMate-grammar support would pull in an oniguruma wasm
 * runtime just for syntax highlighting — Monarch gets equivalent highlighting with
 * zero extra runtime weight, which matters for an offline-first app. If richer
 * grammar-level features (e.g. semantic folding from a real SV parser) are needed
 * later, this is the file to replace, not extend indefinitely.
 */

const keywords = [
  // module/instance structure
  "module", "endmodule", "macromodule", "primitive", "endprimitive", "interface",
  "endinterface", "program", "endprogram", "package", "endpackage", "class",
  "endclass", "extends", "implements", "modport",
  // ports / data
  "input", "output", "inout", "ref", "wire", "reg", "logic", "bit", "byte",
  "shortint", "int", "longint", "integer", "time", "real", "realtime", "shortreal",
  "signed", "unsigned", "packed", "unpacked", "tri", "tri0", "tri1", "triand",
  "trior", "wand", "wor", "supply0", "supply1", "genvar", "parameter", "localparam",
  "defparam", "typedef", "enum", "struct", "union", "const", "var",
  // procedural
  "always", "always_ff", "always_comb", "always_latch", "initial", "final",
  "begin", "end", "if", "else", "case", "casex", "casez", "endcase", "default",
  "for", "foreach", "while", "do", "repeat", "forever", "break", "continue",
  "function", "endfunction", "task", "endtask", "return", "fork", "join",
  "join_any", "join_none", "disable", "wait", "wait_order", "event", "posedge",
  "negedge", "edge", "assign", "deassign", "force", "release", "generate",
  "endgenerate", "specify", "endspecify", "table", "endtable",
  // verification
  "assert", "assume", "cover", "expect", "restrict", "property", "endproperty",
  "sequence", "endsequence", "covergroup", "endgroup", "coverpoint", "cross",
  "randomize", "rand", "randc", "constraint", "inside", "dist", "unique",
  "unique0", "priority", "static", "automatic", "virtual", "pure", "extern",
  "protected", "local",
  // misc
  "import", "export", "clocking", "endclocking", "timeunit", "timeprecision",
  "specparam", "strong0", "strong1", "weak0", "weak1", "highz0", "highz1",
];

const systemTasksPattern = /\$[a-zA-Z_][\w$]*/;
const directivePattern = /`[a-zA-Z_][\w$]*/;

export const verilogLanguage: Monaco.languages.IMonarchLanguage = {
  defaultToken: "",
  tokenPostfix: ".v",
  keywords,

  operators: [
    "=", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<=", ">>=",
    "?", ":", "&&", "||", "!", "~", "&", "|", "^", "~&", "~|", "~^", "^~",
    "==", "!=", "===", "!==", "==?", "!=?", "<", "<=", ">", ">=", "<<", ">>",
    "<<<", ">>>", "+", "-", "*", "/", "%", "**", "->", "<->", "@", "#",
  ],

  symbols: /[=><!~?:&|+\-*/^%]+/,

  tokenizer: {
    root: [
      [directivePattern, "keyword.directive"],
      [systemTasksPattern, "predefined"],
      [/[a-zA-Z_][\w$]*/, { cases: { "@keywords": "keyword", "@default": "identifier" } }],

      { include: "@whitespace" },

      // sized literals: 8'hFF, 4'b1010, 32'd100, '1, '0
      [/\d*'[sS]?[bB][01xXzZ_?]+/, "number.binary"],
      [/\d*'[sS]?[oO][0-7xXzZ_?]+/, "number.octal"],
      [/\d*'[sS]?[dD][\d_xXzZ?]+/, "number"],
      [/\d*'[sS]?[hH][\da-fA-FxXzZ_?]+/, "number.hex"],
      [/\d+[\d_]*\.\d+([eE][+-]?\d+)?/, "number.float"],
      [/\d+[\d_]*/, "number"],

      [/[{}()[\]]/, "@brackets"],
      [/@symbols/, "operator"],

      [/"([^"\\]|\\.)*"/, "string"],
    ],

    whitespace: [
      [/[ \t\r\n]+/, ""],
      [/\/\*/, "comment", "@comment"],
      [/\/\/.*$/, "comment"],
    ],

    comment: [
      [/[^/*]+/, "comment"],
      [/\*\//, "comment", "@pop"],
      [/[/*]/, "comment"],
    ],
  },
};

export const verilogLanguageId = "verilog";
export const systemVerilogLanguageId = "systemverilog";
