import { useState } from "react";

import themeCss from "../../styles/theme.css?raw";
import { Button, Card, Dialog, EmptyState, KeyValueList, Menu, ProgressBar, StatusPill, Table, Tabs, Tooltip, icons } from "../../ui/index.ts";
import { PAIRS, contrast, tokenSet } from "../../ui/tokens.ts";
import "./gallery.css";

const dark = tokenSet(themeCss, "dark");
const light = tokenSet(themeCss, "light");
const COLOURS = Object.keys(dark).filter((k) => /^--(surface|line|fg|teal|state|focus)/.test(k));
const SCALE = ["--text-xs", "--text-sm", "--text-md", "--text-lg", "--text-xl", "--text-2xl"];
const SPACE = ["--space-1", "--space-2", "--space-3", "--space-4", "--space-5", "--space-6", "--space-8"];

const ratio = (set: Record<string, string>, a: string, b: string) => contrast(set[a]!, set[b]!);

function Section({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <section className="gal-section">
      <h2>{title}</h2>
      {children}
    </section>
  );
}

export default function Gallery() {
  const [dialog, setDialog] = useState(false);
  const rows = Array.from({ length: 2000 }, (_, i) => ({ i, name: `row ${i}` }));

  return (
    <div className="ui-scope gal">
      <h1>IndieSilicon design language</h1>
      <p className="gal-note">Dev only. Shows the active theme (the app starts in dark). Ratios are computed from the values in styles/theme.css.</p>

      <Section title="Colour tokens">
        <div className="gal-swatches">
          {COLOURS.map((name) => (
            <div key={name} className="gal-swatch">
              <span className="gal-chip" style={{ background: `var(${name})` }} />
              <code>{name}</code>
              <code className="gal-dim">{dark[name]}</code>
            </div>
          ))}
        </div>
        <h3>Contrast (WCAG 2.x)</h3>
        <p className="gal-note">Text needs 4.5:1, UI boundaries and the focus ring 3:1. The same list runs as a failing test (src/ui/tokens.test.ts).</p>
        <table className="gal-table">
          <thead>
            <tr>
              <th>Foreground</th>
              <th>Background</th>
              <th>Use</th>
              <th>Min</th>
              <th>Dark</th>
              <th>Light</th>
            </tr>
          </thead>
          <tbody>
            {PAIRS.map((p) => {
              const [d, l] = [ratio(dark, p.fg, p.bg), ratio(light, p.fg, p.bg)];
              return (
                <tr key={`${p.fg}/${p.bg}`}>
                  <td>
                    <code>{p.fg}</code>
                  </td>
                  <td>
                    <code>{p.bg}</code>
                  </td>
                  <td>{p.use}</td>
                  <td>{p.min}</td>
                  <td>
                    {d.toFixed(2)} {d >= p.min ? "pass" : "FAIL"}
                  </td>
                  <td>
                    {l.toFixed(2)} {l >= p.min ? "pass" : "FAIL"}
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </Section>

      <Section title="Type, spacing, radius">
        {SCALE.map((s) => (
          <div key={s} style={{ fontSize: `var(${s})` }}>
            <code className="gal-dim">{s}</code> Inter Variable: the quick brown fox 0123456789
          </div>
        ))}
        <div className="ui-code">JetBrains Mono Variable: module top(input clk); // 0O 1lI</div>
        <div className="gal-row">
          {SPACE.map((s) => (
            <div key={s} className="gal-space">
              <span style={{ width: `var(${s})`, height: `var(${s})` }} />
              <code>{s}</code>
            </div>
          ))}
        </div>
        <div className="gal-row">
          {["--radius-sm", "--radius-md", "--radius-lg"].map((r) => (
            <div key={r} className="gal-radius" style={{ borderRadius: `var(${r})` }}>
              <code>{r}</code>
            </div>
          ))}
        </div>
      </Section>

      <Section title="Button">
        <div className="gal-row">
          <Button variant="primary">Primary</Button>
          <Button>Secondary</Button>
          <Button variant="ghost">Ghost</Button>
          <Button variant="icon" label="Run">
            <icons.Play size={16} />
          </Button>
          <Button variant="primary" disabled>
            Disabled
          </Button>
        </div>
      </Section>

      <Section title="Icons (Lucide)">
        <div className="gal-row">
          {Object.entries(icons).map(([name, Icon]) => {
            const I = Icon as icons.IconType;
            return (
              <div key={name} className="gal-icon">
                <I size={20} />
                <code>{name}</code>
              </div>
            );
          })}
        </div>
      </Section>

      <Section title="StatusPill (icon and text, never colour alone)">
        <div className="gal-row">
          <StatusPill status="ok">Passed</StatusPill>
          <StatusPill status="warn">3 warnings</StatusPill>
          <StatusPill status="error">2 errors</StatusPill>
          <StatusPill status="info">Queued</StatusPill>
          <StatusPill status="neutral">Not run</StatusPill>
        </div>
        <div className="gal-learning" role="note">
          <StatusPill status="learning">Learning PDK</StatusPill> Learning PDK banner token: for study, not for tapeout.
        </div>
      </Section>

      <Section title="Tabs">
        <Tabs
          label="Gallery demo"
          tabs={[
            { id: "a", label: "Runs", panel: <p>Runs panel</p> },
            { id: "b", label: "Logs", panel: <p>Logs panel</p> },
            { id: "c", label: "Messages", panel: <p>Messages panel</p> },
          ]}
        />
      </Section>

      <Section title="Card, KeyValueList, ProgressBar">
        <div className="gal-grid">
          <Card title="Last synthesis" actions={<StatusPill status="ok">Success</StatusPill>}>
            <KeyValueList
              items={[
                { label: "Top module", value: <code>counter</code> },
                { label: "PDK", value: "nangate45" },
                { label: "Cells", value: "142" },
              ]}
            />
          </Card>
          <Card title="Progress">
            <ProgressBar label="Placement" value={64} />
            <ProgressBar label="Routing" />
          </Card>
        </div>
      </Section>

      <Section title="Tooltip, Menu, Dialog">
        <div className="gal-row">
          <Tooltip text="Run lint">
            <Button variant="icon" label="Lint">
              <icons.Check size={16} />
            </Button>
          </Tooltip>
          <Menu
            label="File"
            items={[
              { id: "new", label: "New project", onSelect: () => {} },
              { id: "open", label: "Open project", onSelect: () => {} },
              { id: "x", label: "Import (not yet)", onSelect: () => {}, disabled: true },
            ]}
          />
          <Button onClick={() => setDialog(true)}>Open dialog</Button>
        </div>
        <Dialog
          open={dialog}
          title="Delete run?"
          onClose={() => setDialog(false)}
          footer={
            <>
              <Button variant="ghost" onClick={() => setDialog(false)}>
                Cancel
              </Button>
              <Button variant="primary" onClick={() => setDialog(false)}>
                Delete
              </Button>
            </>
          }
        >
          The run record and its logs are removed from this project.
        </Dialog>
      </Section>

      <Section title="EmptyState">
        <Card>
          <EmptyState icon={<icons.FlaskConical size={28} />} title="No simulations yet" hint="Run a testbench to see waveforms and results here." action={<Button variant="primary">Run simulation</Button>} />
        </Card>
      </Section>

      <Section title="Table (2000 rows, windowed)">
        <Table
          label="Gallery rows"
          rows={rows}
          height={160}
          columns={[
            { header: "#", width: "80px", cell: (r) => r.i, align: "right" },
            { header: "Name", width: "1fr", cell: (r) => r.name },
          ]}
        />
      </Section>
    </div>
  );
}
