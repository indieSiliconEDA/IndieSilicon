import { siteConfig } from "./site.config.ts";
import { useTheme } from "./lib/theme.ts";
import { Downloads } from "./components/Downloads.tsx";
import { Footer } from "./components/Footer.tsx";
import { Hero } from "./components/Hero.tsx";
import { Nav } from "./components/Nav.tsx";
import { ToolOrbit } from "./components/ToolOrbit.tsx";
import { Faq, Facts, Features, Gallery, IndieHarness, LocalAi, Open, Pdks, Replay, Stages } from "./components/Sections.tsx";

export default function App() {
  const { theme, toggle } = useTheme();
  return (
    <>
      <a href="#main" className="skip btn btn-primary fixed left-3 top-3 z-50">
        Skip to the content
      </a>
      <Nav theme={theme} onToggle={toggle} />
      <main id="main">
        <Hero theme={theme} />
        <Facts />
        <ToolOrbit />
        <Replay />
        <Stages />
        <Features />
        <IndieHarness />
        <LocalAi />
        <Pdks />
        <Gallery theme={theme} />
        <Downloads />
        <Open />
        <Faq tapeoutProven={siteConfig.tapeoutProven} />
      </main>
      <Footer />
    </>
  );
}
