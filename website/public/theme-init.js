// Runs before first paint (external file: the CSP forbids inline scripts). Dark by default, system preference on a first visit.
(function () {
  var t = "dark";
  try {
    var s = localStorage.getItem("indiesilicon.site.theme");
    if (s === "light" || s === "dark") t = s;
    else if (window.matchMedia("(prefers-color-scheme: light)").matches) t = "light";
  } catch (e) {
    /* storage blocked: keep the default */
  }
  document.documentElement.dataset.theme = t;
})();
