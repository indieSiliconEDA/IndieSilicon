// Runs before first paint. Keep in step with core/theme.ts (same key, same rule).
(function () {
  var theme = "dark";
  try {
    var saved = localStorage.getItem("indie.theme.v1");
    if (saved === "light" || saved === "dark") theme = saved;
    else if (window.matchMedia("(prefers-color-scheme: light)").matches) theme = "light";
  } catch (e) {}
  document.documentElement.dataset.theme = theme;
  document.documentElement.style.colorScheme = theme;
})();
