const sessions = [
  { range: "09:00 – 10:30", apps: [["VS Code · atlas", 65], ["Chrome · github.com", 25]], project: 0 },
  { range: "10:45 – 11:45", apps: [["Chrome · figma.com", 50], ["Notes", 10]], project: 2 },
  { range: "12:00 – 12:30", apps: [["Teams", 30]], project: 1 },
];
const slots = document.querySelectorAll(".slots button");
const project = document.querySelector("#project");
const views = document.querySelectorAll("[data-view]");
let selected = 0;

function row(name, value) {
  const item = document.createElement("p");
  const amount = document.createElement("strong");
  amount.textContent = value;
  item.append(name, amount);
  return item;
}

function updateLabels() {
  slots.forEach((button, i) => {
    const index = sessions[i].project;
    button.dataset.project = index;
    const minutes = sessions[i].apps.reduce((sum, [, n]) => sum + n, 0);
    button.querySelector("small").textContent = `${minutes}m · ${project.options[index].text}`;
  });
  const totals = document.querySelector("#totals");
  const counts = document.querySelector("#counts");
  totals.replaceChildren();
  counts.replaceChildren();
  for (const option of project.options) {
    const group = sessions.filter(s => s.project === option.index);
    const minutes = group.flatMap(s => s.apps).reduce((sum, [, n]) => sum + n, 0);
    const bar = document.createElement("div");
    bar.className = "meter";
    bar.dataset.project = option.index;
    bar.style.width = `${minutes / 180 * 100}%`;
    totals.append(row(option.text, `${minutes}m`), bar);
    if (option.index) counts.append(row(option.text, `${group.length} session${group.length === 1 ? "" : "s"}`));
  }
}

slots.forEach((button, i) => button.addEventListener("click", () => {
  selected = i;
  slots.forEach(slot => slot.setAttribute("aria-pressed", slot === button));
  const session = sessions[i];
  const heading = document.createElement("b");
  heading.textContent = session.range;
  document.querySelector("#summary").replaceChildren(heading, ...session.apps.map(([name, n]) => row(name, `${n}m`)));
  project.selectedIndex = session.project;
}));
project.selectedIndex = sessions[selected].project;
project.addEventListener("change", () => {
  sessions[selected].project = project.selectedIndex;
  updateLabels();
});
updateLabels();
views.forEach(button => button.addEventListener("click", () => {
  for (const view of views) {
    view.setAttribute("aria-pressed", view === button);
    document.getElementById(view.dataset.view).hidden = view !== button;
  }
}));
document.querySelector("#theme").addEventListener("click", () => {
  const demo = document.querySelector(".window");
  demo.style.colorScheme = getComputedStyle(demo).colorScheme === "dark" ? "light" : "dark";
});

async function loadRelease() {
  const status = document.querySelector("#release");
  const formats = [
    ["mac", /_aarch64\.dmg$/i, "Download .dmg"],
    ["windows", /_x64-setup\.exe$/i, "Installer .exe"],
    ["windows", /^kairos-portable-windows\.zip$/i, "Portable .zip"],
  ];
  try {
    const response = await fetch("https://api.github.com/repos/GppCalcagno/Kairos/releases/latest", {
      credentials: "omit", referrerPolicy: "no-referrer", signal: AbortSignal.timeout(8000),
    });
    if (response.status === 404) {
      status.textContent = "In development. No public release yet.";
      return;
    }
    if (!response.ok) throw new Error(`GitHub returned ${response.status}`);
    const release = await response.json();
    let available = 0;
    for (const [platform, pattern, title] of formats) {
      const asset = release.assets.find(a => pattern.test(a.name));
      if (!asset?.browser_download_url?.startsWith("https://github.com/GppCalcagno/Kairos/releases/download/")) continue;
      const link = document.createElement("a");
      link.href = asset.browser_download_url;
      link.className = "btn primary";
      link.textContent = title;
      document.getElementById(platform).append(link);
      available++;
    }
    const date = new Date(release.published_at).toLocaleDateString("en-GB", { dateStyle: "medium" });
    status.textContent = `${release.tag_name} · ${date}` + (available ? "" : " · No matching desktop builds.");
  } catch (error) {
    console.warn("Release lookup failed", error);
    status.textContent = "Could not check downloads. See releases on GitHub.";
  }
}
loadRelease();
