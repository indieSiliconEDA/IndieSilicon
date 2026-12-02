#!/usr/bin/env node
// W10: website gallery screenshots from the real app. Mode "site" of u6b-real-app.mjs (see there for the options).
process.argv.splice(2, 0, "site");
await import("./u6b-real-app.mjs");
