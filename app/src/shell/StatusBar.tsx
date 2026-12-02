import { useContributions } from "../core/registry.ts";

export function StatusBar() {
  const items = useContributions("statusItems");
  return (
    <footer className="statusbar">
      <div className="statusbar__side">
        {items
          .filter((i) => i.side === "left")
          .map((i) => (
            <div key={i.id} className="statusbar__item">
              <i.component />
            </div>
          ))}
      </div>
      <div className="statusbar__side statusbar__side--right">
        {items
          .filter((i) => i.side === "right")
          .map((i) => (
            <div key={i.id} className="statusbar__item">
              <i.component />
            </div>
          ))}
      </div>
    </footer>
  );
}
