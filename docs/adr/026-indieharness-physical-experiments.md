# ADR-026. IndieHarness physical experiments

The first implementation runs standard LibreLane physical experiments from isolated
copies of IndieSilicon projects. Core owns the workflow and calls the existing flow
runner and signoff parsers. The CLI owns local process startup and user approval.
Existing runs and agent tools retain their wire formats.

A campaign reserves each attempt on disk before execution. Its directory stores
the protected input fingerprint, requested settings, outcome and exact run directory.
An interrupted reservation remains charged. Check qualification requires expected
timing corners, both timing senses and existing signoff gates. Historical imports
remain diagnostic. A selected candidate gets a clean run before the CLI offers an edit.

The journal uses immutable JSON records published atomically. A worker claims an
exclusive owner record containing its host, process ID and start time. Recovery
checks the owner identity, preserves completed trials and charges any unfinished
reservation. The operator verifies that backend children have stopped before
recovery.

Reviewed post-global-route repair and timing settings can restart from the preceding state
inside the original isolated snapshot. The shim validates the allowed configuration
changes and hashes the checkpoint and referenced inputs. A rejected checkpoint
starts a full trial. Confirmation always runs from the beginning.

The desktop resolves the installed companion CLI and launches the same worker as
the terminal. A start action binds approval to the plan digest. Applying a
configuration change requires the exact diff reviewed by the user.

Configured functional checks run with the protected project inputs. The
campaign records their results and blocks qualification when required evidence
is missing or a check fails. Optional gate-level simulation uses the exact
trial's final routed netlist. The comparison reports keep missing measurements
visible and separate historical evidence from qualification.

Custom Classic recipes have an explicit CLI entry point. Step registration from a
project plugin requires the approved source hash and runs under the EDA account.
The optimizer continues to use its fixed catalog of supported standard flow settings.
