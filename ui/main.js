const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const byId = (id) => document.getElementById(id);
const all = (selector, inside = document) => [...inside.querySelectorAll(selector)];

/** Changes something. If that fails, tells the user and shows what is really set. */
async function change(command, values) {
  const problem = byId("problem");
  try {
    await invoke(command, values);
    problem.hidden = true;
  } catch (error) {
    problem.textContent = `That didn’t work: ${error}`;
    problem.hidden = false;
    document.activeElement.blur();
    await refresh();
  }
}

const set = (name, value) => change("set", { name, value });

/** Makes one tile for each choice. Later calls only move the mark. */
function showTiles(id, name, choices, chosen) {
  const box = byId(id);
  if (!box.children.length) {
    for (const [value, text] of choices) {
      const input = Object.assign(document.createElement("input"), { type: "radio", name, value });
      input.addEventListener("change", () => set(name, value));
      const label = document.createElement("label");
      const span = Object.assign(document.createElement("span"), { textContent: text });
      label.append(input, span);
      box.append(label);
    }
  }
  for (const input of all("input", box)) input.checked = input.value === chosen;
}

function describeDelay(tenths) {
  if (tenths === 0) return "On time";
  return `${(Math.abs(tenths) / 10).toFixed(1)} s ${tenths > 0 ? "later" : "earlier"}`;
}

function showDelay(id, tenths) {
  const row = byId(id);
  row.querySelector("output").textContent = describeDelay(tenths);
}

function showDisplays(displays) {
  const rows = displays.map((display) => {
    const row = document.createElement("tr");
    const name = document.createElement("th");
    name.scope = "row";
    name.textContent = display.label;
    row.append(name);
    for (const what of ["lyrics", "glow"]) {
      const box = Object.assign(document.createElement("input"), { type: "checkbox", checked: display[what] });
      box.setAttribute("aria-label", `${what} on ${display.label}`);
      const on = displays.filter((d) => d[what]);
      // Off everywhere is what the switches above are for.
      box.disabled = display[what] && on.length === 1;
      box.addEventListener("change", () => {
        const wanted = displays.filter((d) => (d === display ? box.checked : d[what]));
        // The glow is usually everywhere, and then it should also be on screens added later.
        const usual = what === "glow" && wanted.length === displays.length;
        set(`${what}_monitors`, usual ? [] : wanted.map((d) => d.name));
      });
      const cell = document.createElement("td");
      cell.append(box);
      row.append(cell);
    }
    return row;
  });
  const focused = document.activeElement.getAttribute("aria-label");
  byId("displays").replaceChildren(...rows);
  // The boxes are new, but someone may be going through them with the keyboard.
  all("#displays input").find((box) => box.getAttribute("aria-label") === focused)?.focus();
}

function showColors(select, colors) {
  const inputs = all('input[type="color"]', select.parentElement);
  select.value = colors ? "own" : "";
  inputs.forEach((input, i) => {
    input.hidden = !colors;
    if (colors && !isInUse(input)) input.value = [colors].flat()[i];
  });
}

/** Whether the user may be moving a slider or picking a color right now. */
const isInUse = (input) => input === document.activeElement && ["range", "color"].includes(input.type);

/** Keeps a font in the list that was chosen but is gone from this PC. */
function showFont(select, name) {
  if (name && !all("option", select).some((option) => option.value === name)) {
    select.append(new Option(`${name} (not installed)`, name));
  }
}

function showRange(input) {
  input.nextElementSibling.textContent = `${input.value} %`;
}

function show({ settings, song, song_delay, black_screen, displays, styles, modes }) {
  byId("song").textContent = song
    ? `Now playing: ${song}`
    : "No music is playing. Start a song to see your changes on the screen.";
  showTiles("styles", "style", styles, settings.style);
  showTiles("modes", "glow", modes, settings.glow);
  for (const input of all("[data-setting]")) {
    const value = settings[input.dataset.setting];
    if (isInUse(input)) continue;
    if (input.id === "font") showFont(input, value);
    if (input.type === "checkbox") input.checked = value;
    else input.value = value ?? "";
    if (input.type === "range") showRange(input);
  }
  for (const select of all("[data-colors]")) showColors(select, settings[select.dataset.colors]);
  byId("black").checked = black_screen;
  showDelay("song-delay", song_delay);
  showDelay("delay", settings.delay);
  for (const button of all("#song-delay button")) button.disabled = !song;
  showDisplays(displays);
}

for (const input of all("[data-setting]")) {
  if (input.type === "range") input.addEventListener("input", () => showRange(input));
  input.addEventListener("change", () => {
    const value = {
      checkbox: () => input.checked,
      range: () => Number(input.value),
      "select-one": () => input.value || null,
    }[input.type]();
    set(input.dataset.setting, value);
  });
}

for (const select of all("[data-colors]")) {
  const inputs = all('input[type="color"]', select.parentElement);
  const save = () => {
    const colors = inputs.map((input) => input.value);
    set(select.dataset.colors, !select.value ? null : colors.length === 1 ? colors[0] : colors);
  };
  for (const control of [select, ...inputs]) control.addEventListener("change", save);
}

for (const [id, everySong] of [
  ["song-delay", false],
  ["delay", true],
]) {
  for (const button of all("button", byId(id))) {
    const tenths = Number(button.dataset.step);
    button.addEventListener("click", () => change("shift", { tenths, everySong }));
  }
}

// It covers this window too, so here it can only be switched on.
byId("black").addEventListener("change", () => change("show_black_screen"));

const refresh = async () => show(await invoke("page"));

async function start() {
  const fonts = await invoke("fonts");
  byId("font").append(...fonts.map((name) => new Option(name, name)));
  // The tray menu and the music player change things, too.
  await listen("changed", refresh);
  // Screens may have been plugged in or out in the meantime.
  window.addEventListener("focus", refresh);
  await refresh();
}

start();
