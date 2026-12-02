/** @type {import('tailwindcss').Config} */
export default {
  content: ["./index.html", "./src/**/*.{ts,tsx}"],
  theme: {
    extend: {
      fontFamily: {
        sans: ["var(--font-sans)"],
        mono: ["var(--font-code)"],
      },
      colors: {
        s0: "var(--surface-0)",
        s1: "var(--surface-1)",
        s2: "var(--surface-2)",
        s3: "var(--surface-3)",
        line: "var(--line)",
        fg: "var(--fg)",
        muted: "var(--fg-muted)",
        subtle: "var(--fg-subtle)",
        teal: "var(--teal)",
        tealstrong: "var(--teal-strong)",
        tealbg: "var(--teal-bg)",
      },
    },
  },
  plugins: [],
};
