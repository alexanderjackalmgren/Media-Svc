const SPEEDS = [0.25, 0.5, 0.75, 1, 1.25, 1.5, 2];
const COLORS = {
  White: "#ffffff",
  Yellow: "#ffe14a",
  Green: "#3ddc84",
  Cyan: "#4de1ff",
  Blue: "#4d8dff",
  Magenta: "#ff4dce",
  Red: "#ff4d4d",
  Black: "#000000",
};
const FONTS = ["Arial", "Inter", "Georgia", "Courier New", "Verdana"];
const EDGES = ["None", "Drop shadow", "Raised", "Depressed", "Outline"];
const DEFAULT_SUBS = {
  fontColor: "White",
  fontOpacity: 100,
  fontSize: 100,
  sizeChosen: false,
  fontFamily: "Arial",
  edge: "None",
  backgroundColor: "Black",
  backgroundOpacity: 50,
  windowColor: "Black",
  windowOpacity: 0,
};
const SUB_ROWS = [
  ["fontColor", "Font Color", Object.keys(COLORS)],
  ["fontOpacity", "Font Opacity", [25, 50, 75, 100]],
  ["fontSize", "Font Size", [50, 75, 100, 125, 150, 160, 175, 200]],
  ["fontFamily", "Font Family", FONTS],
  ["edge", "Character Edge", EDGES],
  ["backgroundColor", "Background Color", Object.keys(COLORS)],
  ["backgroundOpacity", "Background Opacity", [0, 25, 50, 75, 100]],
  ["windowColor", "Window Color", Object.keys(COLORS)],
  ["windowOpacity", "Window Opacity", [0, 25, 50, 75, 100]],
];

const ICONS = {
  play: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M8 5.5v13l11-6.5z"/></svg>',
  pause: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M7 5h3.5v14H7zm6.5 0H17v14h-3.5z"/></svg>',
  volume: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M5 9h3l4-3.5v13L8 15H5zm9.5 1.2a2.6 2.6 0 0 1 0 3.6l-1.1-1.1a1.1 1.1 0 0 0 0-1.4zm2.2-2.3a5.6 5.6 0 0 1 0 8.2l-1.1-1.1a4 4 0 0 0 0-6z"/></svg>',
  mute: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M5 9h3l4-3.5v13L8 15H5zm10.2.4 1.3 1.3 1.3-1.3 1.1 1.1-1.3 1.3 1.3 1.3-1.1 1.1-1.3-1.3-1.3 1.3-1.1-1.1 1.3-1.3-1.3-1.3z"/></svg>',
  // Material Icons, Apache License 2.0: closed_caption, settings, picture_in_picture_alt, fullscreen, fullscreen_exit.
  cc: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M19 4H5c-1.11 0-2 .9-2 2v12c0 1.1.89 2 2 2h14c1.1 0 2-.9 2-2V6c0-1.1-.9-2-2-2zm-8 7H9.5v-.5h-2v3h2V13H11v1c0 .55-.45 1-1 1H7c-.55 0-1-.45-1-1v-4c0-.55.45-1 1-1h3c.55 0 1 .45 1 1v1zm7 0h-1.5v-.5h-2v3h2V13H18v1c0 .55-.45 1-1 1h-3c-.55 0-1-.45-1-1v-4c0-.55.45-1 1-1h3c.55 0 1 .45 1 1v1z"/></svg>',
  settings: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M19.14 12.94c.04-.3.06-.61.06-.94 0-.32-.02-.64-.07-.94l2.03-1.58c.18-.14.23-.41.12-.61l-1.92-3.32c-.12-.22-.37-.29-.59-.22l-2.39.96c-.5-.38-1.03-.7-1.62-.94L14.4 2.81c-.04-.24-.24-.41-.48-.41h-3.84c-.24 0-.43.17-.47.41L9.25 5.35C8.66 5.59 8.12 5.92 7.63 6.29L5.24 5.33c-.22-.08-.47 0-.59.22L2.74 8.87c-.12.21-.08.47.12.61l2.03 1.58C4.84 11.36 4.8 11.69 4.8 12s.02.64.07.94l-2.03 1.58c-.18.14-.23.41-.12.61l1.92 3.32c.12.22.37.29.59.22l2.39-.96c.5.38 1.03.7 1.62.94l.36 2.54c.05.24.24.41.48.41h3.84c.24 0 .44-.17.47-.41l.36-2.54c.59-.24 1.13-.56 1.62-.94l2.39.96c.22.08.47 0 .59-.22l1.92-3.32c.12-.22.07-.47-.12-.61l-2.01-1.58zM12 15.6c-1.98 0-3.6-1.62-3.6-3.6s1.62-3.6 3.6-3.6 3.6 1.62 3.6 3.6-1.62 3.6-3.6 3.6z"/></svg>',
  pip: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M19 11h-8v6h8v-6zm4 8V4.98C23 3.88 22.1 3 21 3H3c-1.1 0-2 .88-2 1.98V19c0 1.1.9 2 2 2h18c1.1 0 2-.9 2-2zm-2 .02H3V4.97h18v14.05z"/></svg>',
  full: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M7 14H5v5h5v-2H7v-3zm-2-4h2V7h3V5H5v5zm12 7h-3v2h5v-5h-2v3zM14 5v2h3v3h2V5h-5z"/></svg>',
  exit: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M5 16h3v3h2v-5H5v2zm3-8H5v2h5V5H8v3zm6 11h2v-3h3v-2h-5v5zm2-11V5h-2v5h5V8h-3z"/></svg>',
  clock: '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 4a8 8 0 1 1 0 16 8 8 0 0 1 0-16zm-.8 3.2v5.1l3.6 2.1.8-1.3-2.8-1.6V7.2z"/></svg>',
};

const $ = (id) => document.getElementById(id);

let intro = null;
let outro = null;
let hideTimer = 0;
let seeking = false;
let subs = loadSubs();
let boost = 0;
let audio = null;
let bound = false;
let activeCueTrack = null;
let lastPlayerScale = "";
const REFERENCE_PICTURE = 630;

function pictureHeight() {
  const stage = $("stage");
  const media = video();
  const boxW = stage?.clientWidth || 0;
  const boxH = stage?.clientHeight || 0;
  if (!(boxW > 0 && boxH > 0)) return REFERENCE_PICTURE;
  const videoW = media?.videoWidth || 0;
  const videoH = media?.videoHeight || 0;
  if (!(videoW > 0 && videoH > 0)) return boxH;
  return videoH * Math.min(boxW / videoW, boxH / videoH);
}

function playerScale() {
  const raw = Math.pow(pictureHeight() / REFERENCE_PICTURE, 0.62);
  return Math.min(1.22, Math.max(0.66, raw));
}

function captionSizePx() {
  const height = pictureHeight();
  const pref = (Number(subs.fontSize) || 100) / 100;
  const matched = 16.8 * pref * (height / REFERENCE_PICTURE);
  if (height >= REFERENCE_PICTURE) return matched;
  const readable = 13 * pref * Math.min(1.7, Math.max(1, height / 240));
  return Math.max(matched, Math.min(readable, 16.8 * pref));
}

function applyPlayerScale() {
  const stage = $("stage");
  if (!stage || stage.hidden) return;
  layoutPicture();
  const scale = playerScale().toFixed(3);
  if (scale === lastPlayerScale) return;
  lastPlayerScale = scale;
  stage.style.setProperty("--player-scale", scale);
}

function layoutPicture() {
  const stage = $("stage");
  const media = video();
  if (!stage || !media) return;
  const boxW = media.clientWidth;
  const boxH = media.clientHeight;
  const videoW = media.videoWidth;
  const videoH = media.videoHeight;
  let side = 0;
  let band = 0;
  if (boxW > 0 && boxH > 0 && videoW > 0 && videoH > 0) {
    const fit = Math.min(boxW / videoW, boxH / videoH);
    side = Math.max(0, (boxW - videoW * fit) / 2);
    band = Math.max(0, (boxH - videoH * fit) / 2);
  }
  stage.style.setProperty("--picture-left", `${side}px`);
  stage.style.setProperty("--picture-right", `${side}px`);
  stage.style.setProperty("--picture-bottom", `${band}px`);
}

function subtitleDefaults() {
  const pc = window.matchMedia("(min-width: 901px)").matches;
  return { ...DEFAULT_SUBS, fontSize: pc ? 160 : 100 };
}

function loadSubs() {
  const defaults = subtitleDefaults();
  try {
    const saved = JSON.parse(localStorage.getItem("media-svc-subtitles") || "null");
    if (!saved || typeof saved !== "object") return defaults;
    const merged = { ...defaults, ...saved };
    if (saved.sizeChosen !== true && Number(saved.fontSize) === 100) merged.fontSize = defaults.fontSize;
    return merged;
  } catch {
    return defaults;
  }
}

function saveSubs() {
  localStorage.setItem("media-svc-subtitles", JSON.stringify(subs));
}

function video() {
  return $("video");
}

function formatTime(value) {
  if (!Number.isFinite(value) || value < 0) return "0:00";
  const total = Math.floor(value);
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const seconds = total % 60;
  const clock = `${minutes}:${String(seconds).padStart(2, "0")}`;
  return hours ? `${hours}:${String(minutes).padStart(2, "0")}:${String(seconds).padStart(2, "0")}` : clock;
}

function rangeOk(range) {
  return range && Number(range.end) > Number(range.start);
}

function inRange(time, range) {
  return rangeOk(range) && time >= range.start && time < range.end;
}

function setIcon(button, name, label) {
  button.innerHTML = ICONS[name];
  if (label) button.setAttribute("aria-label", label);
}

function showChrome() {
  $("stage").classList.add("chrome-on");
  scheduleHide();
}

function scheduleHide() {
  clearTimeout(hideTimer);
  if (video().paused || !$("player-menu").hidden || seeking) return;
  hideTimer = setTimeout(() => {
    if (!video().paused && $("player-menu").hidden && !seeking) $("stage").classList.remove("chrome-on");
  }, 2500);
}

function placeMark(id, range, duration) {
  const mark = $(id);
  if (!rangeOk(range) || !(duration > 0)) {
    mark.hidden = true;
    return;
  }
  const end = Math.min(range.end, duration);
  mark.hidden = false;
  mark.style.left = `${(range.start / duration) * 100}%`;
  mark.style.width = `${(Math.max(0, end - range.start) / duration) * 100}%`;
}

function updateChrome() {
  applyPlayerScale();
  const media = video();
  const duration = Number.isFinite(media.duration) ? media.duration : 0;
  const time = Number.isFinite(media.currentTime) ? media.currentTime : 0;
  const ratio = duration > 0 ? Math.min(1, time / duration) : 0;
  $("seek-played").style.width = `${ratio * 100}%`;
  $("seek-knob").style.left = `${ratio * 100}%`;
  $("seek").setAttribute("aria-valuemax", String(Math.floor(duration)));
  $("seek").setAttribute("aria-valuenow", String(Math.floor(time)));
  let buffered = 0;
  if (media.buffered?.length && duration > 0) buffered = media.buffered.end(media.buffered.length - 1) / duration;
  $("seek-buffered").style.width = `${Math.min(1, buffered) * 100}%`;
  placeMark("seek-intro", intro, duration);
  placeMark("seek-outro", outro, duration);
  $("player-time").textContent = `${formatTime(time)} / ${formatTime(duration)}`;
  setIcon($("player-play"), media.paused ? "play" : "pause", media.paused ? "Play" : "Pause");
  setIcon($("player-mute"), media.muted || media.volume === 0 ? "mute" : "volume", media.muted ? "Unmute" : "Mute");
  $("player-volume").value = String(media.muted ? 0 : media.volume);
  $("skip-intro").hidden = !inRange(time, intro);
  $("skip-outro").hidden = !inRange(time, outro);
  setIcon($("player-full"), document.fullscreenElement === $("stage") ? "exit" : "full", document.fullscreenElement === $("stage") ? "Exit fullscreen" : "Fullscreen");
  renderCaptions();
}

function seekFromEvent(event) {
  const media = video();
  const duration = media.duration;
  if (!(duration > 0)) return;
  const rect = $("seek").getBoundingClientRect();
  const ratio = Math.min(1, Math.max(0, (event.clientX - rect.left) / rect.width));
  media.currentTime = ratio * duration;
  updateChrome();
}

function showTip(event) {
  const media = video();
  const duration = media.duration;
  if (!(duration > 0)) return;
  const rect = $("seek").getBoundingClientRect();
  const ratio = Math.min(1, Math.max(0, (event.clientX - rect.left) / rect.width));
  const tip = $("seek-tip");
  tip.hidden = false;
  tip.textContent = `${formatTime(ratio * duration)} / ${formatTime(duration)}`;
  tip.style.left = `${ratio * 100}%`;
}

function captionTracks() {
  return [...video().querySelectorAll("track")].map((node) => node.track).filter(Boolean);
}

function selectCaption(index) {
  const tracks = captionTracks();
  if (activeCueTrack) activeCueTrack.removeEventListener("cuechange", renderCaptions);
  tracks.forEach((track, i) => {
    track.mode = i === index ? "hidden" : "disabled";
  });
  activeCueTrack = index >= 0 ? tracks[index] : null;
  if (activeCueTrack) activeCueTrack.addEventListener("cuechange", renderCaptions);
  renderCaptionChoices();
  renderCaptions();
}

function renderCaptionChoices() {
  const list = $("caption-choices");
  list.replaceChildren();
  const tracks = captionTracks();
  const current = tracks.findIndex((track) => track.mode === "hidden" || track.mode === "showing");
  const add = (label, index) => {
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = label;
    if (index === current || (index < 0 && current < 0)) button.classList.add("on");
    button.addEventListener("click", () => selectCaption(index));
    list.appendChild(button);
  };
  add("Off", -1);
  tracks.forEach((track, index) => add(track.label || `Track ${index + 1}`, index));
}

function rgba(name, opacity) {
  const hex = COLORS[name] || "#ffffff";
  const n = Number.parseInt(hex.slice(1), 16);
  return `rgba(${(n >> 16) & 255}, ${(n >> 8) & 255}, ${n & 255}, ${opacity / 100})`;
}

function edgeShadow(edge) {
  if (edge === "Outline") return "-1px -1px 0 #000, 1px -1px 0 #000, -1px 1px 0 #000, 1px 1px 0 #000";
  if (edge === "Drop shadow") return "2px 2px 2px rgba(0,0,0,.85)";
  if (edge === "Raised") return "1px 1px 0 #000, 2px 2px 0 #444";
  if (edge === "Depressed") return "-1px -1px 0 #000, 1px 1px 0 #666";
  return "none";
}

function renderCaptions() {
  const layer = $("caption-layer");
  const cues = activeCueTrack?.activeCues;
  layer.replaceChildren();
  if (!cues?.length) return;
  const windowBox = document.createElement("div");
  windowBox.className = "caption-window";
  windowBox.style.background = rgba(subs.windowColor, subs.windowOpacity);
  for (const cue of cues) {
    const line = document.createElement("div");
    line.className = "caption-line";
    line.textContent = cue.text.replace(/<[^>]+>/g, "");
    line.style.color = rgba(subs.fontColor, subs.fontOpacity);
    line.style.fontFamily = `${subs.fontFamily}, sans-serif`;
    line.style.fontSize = `${captionSizePx().toFixed(2)}px`;
    line.style.background = rgba(subs.backgroundColor, subs.backgroundOpacity);
    line.style.textShadow = edgeShadow(subs.edge);
    windowBox.appendChild(line);
  }
  layer.appendChild(windowBox);
}

function formatSubValue(key, value) {
  if (key.endsWith("Opacity") || key === "fontSize") return `${value}%`;
  return String(value);
}

function renderSubSettings() {
  const list = $("sub-settings-list");
  list.replaceChildren();
  for (const [key, label] of SUB_ROWS) {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "menu-row";
    button.innerHTML = `<span>${label}</span><span>${formatSubValue(key, subs[key])} ›</span>`;
    button.addEventListener("click", () => openSubChoices(key));
    list.appendChild(button);
  }
  const reset = document.createElement("button");
  reset.type = "button";
  reset.className = "menu-reset";
  reset.textContent = "Reset";
  reset.addEventListener("click", () => {
    subs = subtitleDefaults();
    saveSubs();
    renderSubSettings();
    renderCaptions();
  });
  list.appendChild(reset);
}

function openSubChoices(key) {
  const row = SUB_ROWS.find((item) => item[0] === key);
  const list = $("sub-choice-list");
  $("sub-settings-list").hidden = true;
  list.hidden = false;
  list.replaceChildren();
  for (const value of row[2]) {
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = formatSubValue(key, value);
    if (String(subs[key]) === String(value)) button.classList.add("on");
    button.addEventListener("click", () => {
      subs[key] = value;
      if (key === "fontSize") subs.sizeChosen = true;
      saveSubs();
      renderCaptions();
      list.hidden = true;
      $("sub-settings-list").hidden = false;
      renderSubSettings();
    });
    list.appendChild(button);
  }
}

function renderSpeeds() {
  const list = $("speed-choices");
  list.replaceChildren();
  for (const speed of SPEEDS) {
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = `${speed}x`;
    if (video().playbackRate === speed) button.classList.add("on");
    button.addEventListener("click", () => {
      video().playbackRate = speed;
      renderSpeeds();
    });
    list.appendChild(button);
  }
}

function openMenu(tab) {
  $("player-menu").hidden = false;
  $("menu-cc").hidden = tab !== "cc";
  $("menu-speed").hidden = tab !== "speed";
  $("menu-boost").hidden = tab !== "boost";
  $("menu-subs").hidden = true;
  $("player-menu").querySelector(".menu-tabs").hidden = false;
  $("sub-choice-list").hidden = true;
  $("sub-settings-list").hidden = false;
  for (const button of $("player-menu").querySelectorAll(".menu-tab")) {
    button.classList.toggle("on", button.dataset.menu === tab);
  }
  $("player-cc").setAttribute("aria-expanded", "true");
  $("player-settings").setAttribute("aria-expanded", "true");
  if (tab === "cc") renderCaptionChoices();
  if (tab === "speed") renderSpeeds();
  showChrome();
}

function closeMenu() {
  $("player-menu").hidden = true;
  $("player-cc").setAttribute("aria-expanded", "false");
  $("player-settings").setAttribute("aria-expanded", "false");
  scheduleHide();
}

function ensureAudio() {
  if (audio || !window.AudioContext) return;
  try {
    const context = new AudioContext();
    const source = context.createMediaElementSource(video());
    const gain = context.createGain();
    source.connect(gain).connect(context.destination);
    audio = { context, gain };
  } catch {
    audio = null;
  }
}

function applyBoost() {
  $("boost-label").textContent = boost > 0 ? `+${boost}%` : "Off";
  $("boost-range").value = String(boost);
  if (boost > 0) ensureAudio();
  if (audio) {
    audio.gain.gain.value = 1 + boost / 100;
    if (audio.context.state === "suspended") audio.context.resume().catch(() => {});
  }
}

function portraitScreen() {
  return window.innerHeight >= window.innerWidth;
}

function syncForcedLandscape() {
  const stage = $("stage");
  if (!stage) return;
  const forced = document.fullscreenElement === stage
    && matchMedia("(pointer: coarse)").matches
    && portraitScreen();
  stage.classList.toggle("force-landscape", forced);
}

async function toggleFullscreen() {
  const stage = $("stage");
  try {
    if (document.fullscreenElement) {
      stage.classList.remove("force-landscape");
      await document.exitFullscreen();
      screen.orientation?.unlock?.();
    } else {
      await stage.requestFullscreen();
      if (matchMedia("(pointer: coarse)").matches) {
        try {
          await screen.orientation?.lock?.("landscape");
        } catch {
          /* Some phones and tablets refuse orientation lock. */
        }
      }
    }
  } catch {
    /* Fullscreen can be refused by the browser. */
  }
  syncForcedLandscape();
  lastPlayerScale = "";
  updateChrome();
}

function onKey(event) {
  if ($("player").hidden || $("stage").hidden) return;
  const tag = event.target?.tagName;
  if (tag === "INPUT" || tag === "SELECT" || tag === "TEXTAREA") return;
  const key = event.key;
  if (key === " " || key === "k") {
    event.preventDefault();
    video().paused ? video().play().catch(() => {}) : video().pause();
  } else if (key === "ArrowLeft" || key === "j") {
    video().currentTime = Math.max(0, video().currentTime - 10);
  } else if (key === "ArrowRight" || key === "l") {
    video().currentTime = Math.min(video().duration || 0, video().currentTime + 10);
  } else if (key === "m") {
    video().muted = !video().muted;
  } else if (key === "f") {
    toggleFullscreen();
  } else if (key === "c") {
    const tracks = captionTracks();
    const on = tracks.some((track) => track.mode === "hidden");
    selectCaption(on ? -1 : 0);
  }
}

export function bindPlayer() {
  if (bound) return;
  bound = true;
  const media = video();
  setIcon($("player-play"), "play", "Play");
  setIcon($("player-mute"), "volume", "Mute");
  setIcon($("player-cc"), "cc", "Captions and settings");
  setIcon($("player-settings"), "settings", "Settings");
  setIcon($("player-pip"), "pip", "Picture in picture");
  setIcon($("player-full"), "full", "Fullscreen");
  $("player-menu").querySelector('[data-menu="cc"]').innerHTML = ICONS.cc;
  $("player-menu").querySelector('[data-menu="speed"]').innerHTML = ICONS.clock;
  $("player-menu").querySelector('[data-menu="boost"]').innerHTML = ICONS.volume;
  if (!document.pictureInPictureEnabled) $("player-pip").hidden = true;

  $("stage").addEventListener("pointermove", showChrome);
  $("stage").addEventListener("pointerdown", showChrome);
  media.addEventListener("click", () => {
    if (!$("player-menu").hidden) {
      closeMenu();
      return;
    }
    media.paused ? media.play().catch(() => {}) : media.pause();
  });
  media.addEventListener("play", () => { updateChrome(); scheduleHide(); });
  media.addEventListener("pause", () => { $("stage").classList.add("chrome-on"); updateChrome(); });
  media.addEventListener("timeupdate", updateChrome);
  media.addEventListener("durationchange", updateChrome);
  media.addEventListener("progress", updateChrome);
  media.addEventListener("volumechange", updateChrome);

  $("player-play").addEventListener("click", () => {
    media.paused ? media.play().catch(() => {}) : media.pause();
  });
  $("player-mute").addEventListener("click", () => {
    media.muted = !media.muted;
  });
  $("player-volume").addEventListener("input", () => {
    media.volume = Number($("player-volume").value);
    media.muted = media.volume === 0;
  });
  $("player-back10").addEventListener("click", () => {
    media.currentTime = Math.max(0, media.currentTime - 10);
  });
  $("player-fwd10").addEventListener("click", () => {
    media.currentTime = Math.min(media.duration || 0, media.currentTime + 10);
  });
  $("player-cc").addEventListener("click", () => {
    $("player-menu").hidden ? openMenu("cc") : closeMenu();
  });
  $("player-settings").addEventListener("click", () => {
    $("player-menu").hidden ? openMenu("cc") : closeMenu();
  });
  $("player-pip").addEventListener("click", async () => {
    try {
      if (document.pictureInPictureElement) await document.exitPictureInPicture();
      else await media.requestPictureInPicture();
    } catch {
      /* Picture-in-picture can be refused by the browser. */
    }
  });
  media.addEventListener("enterpictureinpicture", () => {
    if (activeCueTrack) activeCueTrack.mode = "showing";
  });
  media.addEventListener("leavepictureinpicture", () => {
    if (activeCueTrack) activeCueTrack.mode = "hidden";
    renderCaptions();
  });
  $("player-full").addEventListener("click", toggleFullscreen);
  $("skip-intro").addEventListener("click", () => {
    if (rangeOk(intro)) media.currentTime = intro.end;
  });
  $("skip-outro").addEventListener("click", () => {
    if (rangeOk(outro)) media.currentTime = Math.min(outro.end, media.duration || outro.end);
  });

  const seek = $("seek");
  seek.addEventListener("pointerdown", (event) => {
    seeking = true;
    seek.setPointerCapture(event.pointerId);
    seekFromEvent(event);
    showChrome();
  });
  seek.addEventListener("pointermove", (event) => {
    showTip(event);
    if (seeking) seekFromEvent(event);
  });
  seek.addEventListener("pointerup", () => { seeking = false; scheduleHide(); });
  seek.addEventListener("pointerleave", () => { $("seek-tip").hidden = true; });

  for (const button of $("player-menu").querySelectorAll(".menu-tab")) {
    button.addEventListener("click", () => openMenu(button.dataset.menu));
  }
  $("menu-close").addEventListener("click", closeMenu);
  $("open-sub-settings").addEventListener("click", () => {
    $("player-menu").querySelector(".menu-tabs").hidden = true;
    $("menu-cc").hidden = true;
    $("menu-subs").hidden = false;
    $("sub-settings-list").hidden = false;
    $("sub-choice-list").hidden = true;
    renderSubSettings();
  });
  $("sub-settings-back").addEventListener("click", () => {
    if (!$("sub-choice-list").hidden) {
      $("sub-choice-list").hidden = true;
      $("sub-settings-list").hidden = false;
      return;
    }
    $("menu-subs").hidden = true;
    $("menu-cc").hidden = false;
    $("player-menu").querySelector(".menu-tabs").hidden = false;
    renderCaptionChoices();
  });
  $("sub-settings-close").addEventListener("click", closeMenu);
  $("boost-range").addEventListener("input", () => {
    boost = Number($("boost-range").value);
    applyBoost();
  });
  document.addEventListener("fullscreenchange", () => {
    if (!document.fullscreenElement) {
      $("stage").classList.remove("force-landscape");
      screen.orientation?.unlock?.();
    }
    syncForcedLandscape();
    lastPlayerScale = "";
    updateChrome();
  });
  window.addEventListener("resize", () => {
    syncForcedLandscape();
    lastPlayerScale = "";
    updateChrome();
  });
  screen.orientation?.addEventListener?.("change", () => {
    syncForcedLandscape();
    lastPlayerScale = "";
    updateChrome();
  });
  if (window.ResizeObserver) {
    new ResizeObserver(() => {
      lastPlayerScale = "";
      updateChrome();
    }).observe($("stage"));
  }
  media.addEventListener("loadedmetadata", () => {
    lastPlayerScale = "";
    updateChrome();
  });
  document.addEventListener("keydown", onKey);
}

export function preparePlayer(play) {
  bindPlayer();
  intro = play?.intro || null;
  outro = play?.outro || null;
  const media = video();
  media.playbackRate = 1;
  $("stage").hidden = false;
  $("stage").classList.add("chrome-on");
  lastPlayerScale = "";
  applyPlayerScale();
  closeMenu();
  for (const track of [...media.querySelectorAll("track")]) track.remove();
  activeCueTrack = null;
  for (const track of play?.tracks || []) {
    if (!track?.url) continue;
    const node = document.createElement("track");
    node.kind = "captions";
    node.label = track.label || "Subtitles";
    node.srclang = track.lang || "und";
    node.src = track.url;
    if (track.default) node.default = true;
    media.appendChild(node);
  }
  const nodes = [...media.querySelectorAll("track")];
  const preferred = nodes.findIndex((node) => node.default);
  const choose = () => selectCaption(preferred >= 0 ? preferred : (nodes.length ? 0 : -1));
  if (nodes.length) {
    let left = nodes.length;
    for (const node of nodes) {
      node.addEventListener("load", () => {
        left -= 1;
        if (left <= 0) choose();
      }, { once: true });
    }
    setTimeout(choose, 800);
  } else {
    choose();
  }
  applyBoost();
  updateChrome();
}

export function resetPlayer() {
  clearTimeout(hideTimer);
  intro = null;
  outro = null;
  activeCueTrack = null;
  seeking = false;
  closeMenu();
  $("caption-layer").replaceChildren();
  $("skip-intro").hidden = true;
  $("skip-outro").hidden = true;
  $("stage").hidden = true;
  $("stage").classList.remove("chrome-on", "force-landscape");
  if (document.fullscreenElement === $("stage")) document.exitFullscreen().catch(() => {});
  if (document.pictureInPictureElement) document.exitPictureInPicture().catch(() => {});
}
