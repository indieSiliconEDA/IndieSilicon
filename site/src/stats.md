# Downloads

How often each IndieSilicon release file was downloaded, as GitHub counts it. This page asks
GitHub's public releases API when you open it; IndieSilicon itself sends nothing anywhere and does not
count its users (ADR-022). An engine download is counted when a setup fetches it.

<div id="stats">Loading the counts from GitHub…</div>

<noscript>This page needs JavaScript. The same numbers are on
<a href="https://github.com/indieSiliconEDA/IndieSilicon/releases">the releases page</a>.</noscript>

<script>
(async () => {
  const out = document.getElementById("stats");
  const esc = (s) => String(s).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);
  try {
    const r = await fetch("https://api.github.com/repos/indieSiliconEDA/IndieSilicon/releases?per_page=100");
    if (!r.ok) throw new Error(`GitHub answered ${r.status}`);
    const releases = await r.json();
    let total = 0;
    const rows = releases.flatMap((rel) =>
      rel.assets
        // One engine setup fetches every part; count the first part only.
        .filter((a) => !/\.(sha256|sig|json)$/i.test(a.name) && !/\.part(?!0+$)\d+$/.test(a.name))
        .map((a) => {
          total += a.download_count;
          return `<tr><td>${esc(rel.name || rel.tag_name)}</td><td>${esc(a.name)}</td><td style="text-align:right">${a.download_count}</td></tr>`;
        }),
    );
    out.innerHTML = rows.length
      ? `<p><strong>${total}</strong> downloads in all.</p><table><thead><tr><th>Release</th><th>File</th><th>Downloads</th></tr></thead><tbody>${rows.join("")}</tbody></table>`
      : "No release files yet.";
  } catch (e) {
    out.textContent = `Could not read the counts (${e.message}). GitHub allows 60 requests an hour per address; try again later.`;
  }
})();
</script>
