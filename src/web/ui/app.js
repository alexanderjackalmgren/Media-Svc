import { bindPlayer, preparePlayer, resetPlayer } from "./player.js";

const $ = (id) => document.getElementById(id);
bindPlayer();

const STATUSES = {
  CURRENT: "Watching",
  REPEATING: "Rewatching",
  PLANNING: "Planning",
  PAUSED: "Paused",
  COMPLETED: "Completed",
  DROPPED: "Dropped",
};
const AUTH_ERRORS = {
  not_configured: "Add the server AniList client ID and secret in setup, then try again.",
  no_session: "Connect AniList before continuing.",
  pin_required: "Set a PIN for this AniList account.",
  anilist_taken: "That AniList account is already linked to another local user.",
  state_invalid: "That sign-in expired or was already used. Connect again.",
  access_denied: "AniList access was declined.",
  anilist_unauthorized: "AniList refused the sign-in. Check the client ID, client secret, and redirect URI, then connect again.",
  anilist_unavailable: "Could not reach AniList. Try again in a moment.",
  anilist_rate_limited: "AniList is rate limiting requests. Try again in a minute.",
};
const EMBED_THROTTLE_MS = 5000;
const DISCOVER_DEBOUNCE_MS = 300;
const DISCOVER_PER_PAGE = 50;
const LIST_CHOICES = [
  ["CURRENT", "Watching"],
  ["PLANNING", "Planning"],
  ["COMPLETED", "Completed"],
  ["PAUSED", "Paused"],
  ["DROPPED", "Dropped"],
];
const MEDIA_STATUS = {
  FINISHED: "Finished",
  RELEASING: "Releasing",
  NOT_YET_RELEASED: "Not yet released",
  CANCELLED: "Cancelled",
  HIATUS: "Hiatus",
};
const MEDIA_STATUS_CARD = {
  ...MEDIA_STATUS,
  NOT_YET_RELEASED: "Upcoming",
};

let library = { entries: [], providers: [] };
let users = { users: [], anilist_configured: false };
let me = null;
let setup = null;
let wizardStep = 1;
let wizardAuthError = "";
let loginUser = null;
let splashTimer = 0;
let pendingSeries = null;
let status = "CURRENT";
let view = "library";
let discoverSort = "TRENDING_DESC";
let discoverPage = { results: [], page: 1, hasNextPage: false };
let discoverTimer = 0;
let discoverSeq = 0;
let discoverLoading = false;
const discoverMoreObserver = new IntersectionObserver((entries) => {
  if (view === "discover" && entries.some((entry) => entry.isIntersecting)) {
    loadDiscover({ append: true });
  }
}, { rootMargin: "480px" });
let discoverFilters = { genres: [], tags: [] };
let selectedGenres = [];
let selectedTags = [];
let filtersOpen = false;
let filtersLoaded = false;
let lastTagQuery = "";
let seriesPage = null;
let seriesReturn = "library";
let notifications = { unread: 0, entries: [] };
let airingState = { entries: [] };
let airingTimer = 0;
let friendsState = { friends: [], watched: {} };
let friendsError = "";
let airingSeq = 0;
let notifyTimer = 0;
let selected = null;
let lang = "sub";
let hls = null;
let playing = null;
let playMode = null;
let allowedOrigin = null;
let lastPosted = 0;
let lastEmbedPost = 0;
let embedPosition = 0;
let embedCompleted = false;
let progressTimer = 0;
let embedListener = null;
let playSeq = 0;
let countdownTimer = 0;
let countdownResolve = null;
let holdAutoplay = false;
let episodeFinished = false;

async function api(path, options) {
  const { response, body } = await request(path, options);
  if (!response.ok) throw Object.assign(new Error(body?.message ?? `Request failed (${response.status}).`), {
    status: response.status,
    code: body?.code,
  });
  return body;
}

async function request(path, options) {
  let response;
  try {
    response = await fetch(path, options);
  } catch {
    throw new Error("Could not reach Media-Svc. Is it still running?");
  }
  const body = await response.json().catch(() => null);
  return { response, body };
}

function el(tag, props = {}, ...children) {
  const node = Object.assign(document.createElement(tag), props);
  node.append(...children);
  return node;
}

const NOTICE_MS = 5000;
let noticeTimer = 0;

function notice(message, isError = false) {
  clearTimeout(noticeTimer);
  $("notice").textContent = message;
  $("notice").classList.toggle("error", isError);
  $("notice").hidden = !message;
  if (!message) return;
  noticeTimer = setTimeout(() => {
    $("notice").hidden = true;
    $("notice").textContent = "";
  }, NOTICE_MS);
}

const titleOf = (e) => e.title_english || e.title_romaji || `AniList #${e.anilist_id}`;
const episodeCountOf = (e) => e.episodes ?? (e.next_airing_episode > 1 ? e.next_airing_episode - 1 : null);
const progressOf = (e) => `${e.progress} / ${episodeCountOf(e) ?? "?"}`;

function behind(e) {
  return e.next_airing_episode ? Math.max(0, e.next_airing_episode - 1 - e.progress) : 0;
}

function setLang(next, persist = false) {
  lang = next === "dub" ? "dub" : "sub";
  for (const group of [$("dialog-lang"), $("player-lang"), $("series-lang")]) {
    for (const button of group.querySelectorAll("button")) {
      button.setAttribute("aria-pressed", String(button.dataset.lang === lang));
    }
  }
  if (persist && me && me.audio_lang !== lang) {
    me.audio_lang = lang;
    api("/api/me", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ audio_lang: lang }),
    }).catch((e) => notice(e.message, true));
  }
}

function applyInstance(name) {
  const title = name || "Media-Svc";
  document.title = title;
  $("instance-name").textContent = title;
  if ($("setup-landing-title")) $("setup-landing-title").textContent = `Welcome to ${title}`;
}

function avatarFallback(user, className = "user-avatar") {
  const name = user?.username || "?";
  const avatar = user?.avatar;
  const preset = avatar?.startsWith("preset:") ? avatar.slice(7) : "teal";
  return el("span", { className: `${className} fallback preset-${preset}`, textContent: name.slice(0, 1).toUpperCase() });
}

function avatarNode(user, className = "user-avatar") {
  const avatar = user?.avatar;
  if (avatar && (avatar.startsWith("https://") || avatar.startsWith("/avatars/"))) {
    const img = el("img", { className, src: avatar, alt: "" });
    img.addEventListener("error", () => img.replaceWith(avatarFallback(user, className)));
    return img;
  }
  return avatarFallback(user, className);
}

function hideAppViews() {
  $("player").hidden = true;
  $("series-view").hidden = true;
  $("library-view").hidden = true;
  $("airing-view").hidden = true;
  $("settings-view").hidden = true;
  $("user-select").hidden = true;
  $("wizard").hidden = true;
  $("setup-landing").hidden = true;
  $("totp-setup").hidden = true;
  $("splash").hidden = true;
  document.body.classList.remove("series-open");
  closeUserPop();
  closeNotifyPop();
}

function closeUserPop() {
  $("user-pop").hidden = true;
  $("user-menu").setAttribute("aria-expanded", "false");
}

function closeNotifyPop() {
  $("notify-pop").hidden = true;
  $("notify-bell").setAttribute("aria-expanded", "false");
}

function setAppNav(visible) {
  $("app-nav").hidden = !visible;
  $("notify-bell").hidden = !visible || !me;
  if (!visible) {
    closeNotifyPop();
    return;
  }
  const settings = !$("settings-view").hidden;
  const series = !$("series-view").hidden;
  $("nav-library").setAttribute("aria-pressed", String(!settings && (series ? seriesReturn !== "discover" && seriesReturn !== "airing" : view === "library")));
  $("nav-discover").setAttribute("aria-pressed", String(!settings && (series ? seriesReturn === "discover" : view === "discover")));
  $("nav-airing").setAttribute("aria-pressed", String(!settings && (series ? seriesReturn === "airing" : view === "airing")));
  $("nav-settings").setAttribute("aria-pressed", String(settings));
}

function poster(src) {
  const wrap = el("span", { className: "poster" });
  wrap.append(src
    ? el("img", { src, alt: "", loading: "lazy" })
    : el("span", { className: "no-cover" }));
  return wrap;
}

function friendsFor(anilistId) {
  return friendsState.watched?.[String(anilistId)] ?? [];
}

function friendLabel(friends) {
  const names = friends.map((friend) => friend.name);
  if (names.length === 1) return `${names[0]} has watched this`;
  if (names.length === 2) return `${names[0]} and ${names[1]} have watched this`;
  return `${names.slice(0, -1).join(", ")}, and ${names.at(-1)} have watched this`;
}

function friendMark(anilistId) {
  const friends = friendsFor(anilistId);
  if (!friends.length) return null;
  const mark = el("span", { className: "friend-pill" });
  mark.setAttribute("aria-label", friendLabel(friends));
  mark.append(
    el("img", { src: "/friend-icon.png", alt: "" }),
    el("span", { className: "friend-count", textContent: String(friends.length) }),
    el("span", { className: "friend-tip" },
      el("span", { className: "friend-tip-label", textContent: "Watched by" }),
      el("span", { className: "friend-tip-names", textContent: friends.map((friend) => friend.name).join(", ") })),
  );
  return mark;
}

function paintFriendMark(cover, anilistId) {
  cover.querySelector(".friend-pill")?.remove();
  const mark = friendMark(anilistId);
  if (!mark) return;
  if (cover.closest(".relation-card")) mark.title = friendLabel(friendsFor(anilistId));
  cover.append(mark);
}

async function loadFriends() {
  friendsError = "";
  if (!me?.anilist || me.anilist.expired) {
    friendsState = { friends: [], watched: {} };
    return;
  }
  try {
    friendsState = await api("/api/friends");
  } catch (error) {
    friendsState = { friends: [], watched: {} };
    friendsError = error.message;
  }
  if (!$("series-view").hidden && seriesPage) renderSeries();
  else if (!$("library-view").hidden) render();
}

const discoverTitle = (e) => e.title_user_preferred || e.title_english || e.title_romaji || `AniList #${e.anilist_id}`;

function render() {
  const { account, anilist_configured: configured, refreshed_at: refreshed, entries } = library;
  const linked = account?.anilist && !account.anilist.expired;
  $("account").textContent = account
    ? `${account.username}${linked && refreshed && library.library_source === "anilist" ? `, updated ${new Date(refreshed * 1000).toLocaleString()}` : account.anilist ? "" : ", AniList not linked"}`
    : configured ? "Not connected" : "AniList is not configured";
  $("library-meta").hidden = view === "discover";
  $("library-meta").textContent = account && view !== "discover"
    ? (linked && refreshed && library.library_source === "anilist" ? `Updated ${new Date(refreshed * 1000).toLocaleString()}` : account.anilist ? "" : "AniList not linked")
    : "";
  $("refresh").hidden = !linked;
  $("switch-user").hidden = !account;
  $("user-menu").hidden = !account;
  $("notify-bell").hidden = !account;
  $("settings-open").hidden = !account;
  $("connect").hidden = true;
  setAppNav(Boolean(account));
  if (account) {
    $("user-menu").replaceChildren(avatarNode(account), el("span", { className: "user-menu-name", textContent: account.username }));
  } else {
    $("notify-count").hidden = true;
    closeNotifyPop();
  }

  const counts = {};
  for (const e of entries) counts[e.status] = (counts[e.status] ?? 0) + 1;
  const present = [...new Set([...Object.keys(STATUSES), ...Object.keys(counts)])].filter((s) => counts[s]);
  if (!counts[status]) status = present[0] ?? "CURRENT";
  const tabs = present.map((s) => {
    const tab = el("button", { type: "button", textContent: `${STATUSES[s] ?? s} ${counts[s]}` });
    tab.setAttribute("aria-pressed", view === "library" && s === status);
    tab.addEventListener("click", () => { view = "library"; status = s; render(); });
    return tab;
  });
  $("tabs").replaceChildren(...tabs);
  $("tabs").hidden = view === "discover";

  const discovering = view === "discover";
  $("controls").hidden = discovering || !entries.length;
  $("discover-controls").hidden = !discovering;
  $("discover-filters").hidden = !discovering || !filtersOpen;
  $("discover-active").hidden = !discovering || !(selectedGenres.length || selectedTags.length);
  $("grid").hidden = discovering;
  $("discover-grid").hidden = !discovering;
  if (!discovering) {
    $("discover-more").hidden = true;
    discoverMoreObserver.disconnect();
  }

  if (discovering) {
    for (const chip of $("discover-chips").querySelectorAll("button")) {
      chip.setAttribute("aria-pressed", chip.dataset.sort === discoverSort);
      chip.disabled = Boolean($("discover-search").value.trim());
    }
    $("discover-filters-toggle").setAttribute("aria-expanded", String(filtersOpen));
    const selectedCount = selectedGenres.length + selectedTags.length;
    $("discover-filters-toggle").textContent = selectedCount
      ? `Filters · ${selectedCount}`
      : "Filters";
    renderDiscoverFilters();
    $("discover-grid").replaceChildren(...discoverPage.results.map(discoverCard));
    schedulePosterPillFit();
    $("empty").textContent = discoverPage.results.length ? "" : (discoverPage.message || "No titles match.");
    $("empty").hidden = discoverPage.results.length > 0 || !$("empty").textContent;
    const more = $("discover-more");
    discoverMoreObserver.disconnect();
    if (discoverPage.results.length && discoverPage.message) {
      more.hidden = false;
      more.textContent = discoverPage.message;
    } else if (discoverPage.hasNextPage) {
      more.hidden = false;
      more.textContent = "Scroll for more titles";
      discoverMoreObserver.observe(more);
    } else {
      more.hidden = true;
      more.textContent = "";
    }
    return;
  }

  const query = $("search").value.trim().toLowerCase();
  const shown = entries.filter((e) => query
    ? [e.title_english, e.title_romaji].some((t) => t?.toLowerCase().includes(query))
    : e.status === status);
  $("grid").replaceChildren(...shown.map(card));

  $("empty").textContent = entries.length ? "No titles match."
    : !configured ? AUTH_ERRORS.not_configured
    : !account ? "Connect AniList to load your library."
    : refreshed ? "Your AniList anime list is empty."
    : "Refresh to load your library.";
  $("empty").hidden = shown.length > 0;
  schedulePosterPillFit();
}

function schedulePosterPillFit() {
  requestAnimationFrame(() => {
    fitPosterPills();
    requestAnimationFrame(fitPosterPills);
  });
}

function fitPosterPills() {
  const grid = view === "discover" ? $("discover-grid") : $("grid");
  if (!grid || grid.hidden) return;
  for (const poster of grid.querySelectorAll(".poster")) {
    const statusEl = poster.querySelector(".status-pill-card");
    const watchEl = poster.querySelector(".watch-pill");
    poster.classList.remove("stack-status");
    if (!statusEl || !watchEl || poster.clientWidth === 0) continue;
    const needed = statusEl.offsetWidth + watchEl.offsetWidth + 11;
    if (needed > poster.clientWidth) poster.classList.add("stack-status");
  }
}

function card(e) {
  const cover = poster(e.cover_url);
  const pill = el("span", { className: "watch-pill", textContent: progressOf(e) });
  if (behind(e)) pill.append(el("span", { className: "behind", textContent: ` · ${behind(e)} behind` }));
  cover.append(pill);
  const airing = MEDIA_STATUS_CARD[e.media_status] ?? e.media_status;
  if (airing) cover.append(el("span", { className: "status-pill-card", textContent: airing }));
  if (e.average_score != null) {
    cover.append(el("span", {
      className: "score-pill",
      textContent: `⭐${(e.average_score / 10).toFixed(1)}`,
    }));
  }
  paintFriendMark(cover, e.anilist_id);
  const button = el("button", { type: "button", className: "card" },
    cover, el("span", { className: "title", textContent: titleOf(e) }));
  button.addEventListener("click", () => openSeries(e.anilist_id));
  return el("li", {}, button);
}

function discoverEpisodeCount(item) {
  if (item.episodes != null) return item.episodes;
  if (item.next_airing_episode > 1) return item.next_airing_episode - 1;
  return null;
}

function discoverCard(item) {
  const cover = poster(item.cover_url);
  const episodes = discoverEpisodeCount(item);
  const count = episodes != null ? String(episodes) : "?";
  if (count.length >= 4) cover.classList.add("wide-count");
  cover.append(el("span", {
    className: "watch-pill",
    textContent: count,
  }));
  const status = MEDIA_STATUS_CARD[item.status] ?? item.status;
  if (status) cover.append(el("span", { className: "status-pill-card", textContent: status }));
  if (item.average_score != null) {
    cover.append(el("span", {
      className: "score-pill",
      textContent: `⭐${(item.average_score / 10).toFixed(1)}`,
    }));
  }
  paintFriendMark(cover, item.anilist_id);
  const open = el("button", { type: "button", className: "card" },
    cover,
    el("span", { className: "title", textContent: discoverTitle(item) }));
  open.addEventListener("click", () => openSeries(item.anilist_id));
  return el("li", { className: "discover-card" }, open);
}

function scheduleDiscover() {
  clearTimeout(discoverTimer);
  discoverTimer = setTimeout(() => loadDiscover(), DISCOVER_DEBOUNCE_MS);
}

function toggleValue(list, value) {
  return list.includes(value) ? list.filter((item) => item !== value) : [...list, value];
}

function selectedChip(kind, value) {
  const chip = el("button", { type: "button", textContent: `${value} ×` });
  chip.setAttribute("aria-pressed", "true");
  chip.setAttribute("aria-label", `Remove ${kind} ${value}`);
  chip.addEventListener("click", () => {
    if (kind === "genre") selectedGenres = selectedGenres.filter((item) => item !== value);
    else selectedTags = selectedTags.filter((item) => item !== value);
    scheduleDiscover();
    render();
  });
  return chip;
}

function updateScrollHint(list, hint, moreText, endText) {
  const canScroll = list.scrollHeight > list.clientHeight + 2;
  hint.hidden = !canScroll;
  if (!canScroll) return;
  const atEnd = list.scrollHeight - list.clientHeight - list.scrollTop <= 4;
  hint.textContent = atEnd ? endText : moreText;
}

function renderDiscoverFilters() {
  const genreList = $("discover-genres");
  const tagList = $("discover-tags");
  const genreScroll = genreList.scrollTop;
  const tagScroll = tagList.scrollTop;
  const query = $("discover-tag-search").value.trim().toLowerCase();
  const queryChanged = query !== lastTagQuery;
  lastTagQuery = query;

  genreList.replaceChildren(...discoverFilters.genres.map((genre) => {
    const chip = el("button", { type: "button", textContent: genre });
    chip.setAttribute("aria-pressed", selectedGenres.includes(genre));
    chip.addEventListener("click", () => {
      selectedGenres = toggleValue(selectedGenres, genre);
      scheduleDiscover();
      render();
    });
    return chip;
  }));
  $("discover-selected-genre-list").replaceChildren(...selectedGenres.map((genre) => selectedChip("genre", genre)));
  $("discover-selected-genre-empty").hidden = selectedGenres.length > 0;
  $("discover-genre-hint").textContent = discoverFilters.genres.length
    ? `${discoverFilters.genres.length} genres`
    : "";

  $("discover-selected-tag-list").replaceChildren(...selectedTags.map((tag) => selectedChip("tag", tag)));
  $("discover-selected-tag-empty").hidden = selectedTags.length > 0;

  const tags = discoverFilters.tags.filter((tag) => !query
    || tag.name.toLowerCase().includes(query)
    || tag.category?.toLowerCase().includes(query));
  tagList.replaceChildren(...tags.map((tag) => {
    const button = el("button", { type: "button" }, tag.name);
    if (tag.category) button.append(el("span", { className: "muted", textContent: tag.category }));
    button.setAttribute("role", "option");
    button.setAttribute("aria-selected", String(selectedTags.includes(tag.name)));
    button.setAttribute("aria-pressed", String(selectedTags.includes(tag.name)));
    button.addEventListener("click", () => {
      selectedTags = toggleValue(selectedTags, tag.name);
      scheduleDiscover();
      render();
    });
    return button;
  }));
  $("discover-tag-hint").textContent = query
    ? `${tags.length} matching tag${tags.length === 1 ? "" : "s"}`
    : `${discoverFilters.tags.length} tags`;

  genreList.scrollTop = genreScroll;
  tagList.scrollTop = queryChanged ? 0 : tagScroll;
  updateScrollHint(genreList, $("discover-genre-scroll-hint"), "Scroll for more genres", "End of the genre list");
  updateScrollHint(tagList, $("discover-tag-scroll-hint"), "Scroll the list for more tags", "End of the tag list");

  const pills = [
    ...selectedGenres.map((genre) => ["genre", genre]),
    ...selectedTags.map((tag) => ["tag", tag]),
  ];
  $("discover-pills").replaceChildren(...pills.map(([kind, value]) => selectedChip(kind, value)));
}

async function loadDiscoverFilters() {
  if (filtersLoaded) return;
  try {
    const adult = me && !me.hide_adult ? "?include_adult=true" : "";
    discoverFilters = await api(`/api/discover/filters${adult}`);
    filtersLoaded = true;
    render();
  } catch (e) {
    notice(e.message, true);
  }
}

function discoverParams(page) {
  const params = new URLSearchParams({ page: String(page), per_page: String(DISCOVER_PER_PAGE) });
  const q = $("discover-search").value.trim();
  if (q) params.set("q", q);
  else params.set("sort", discoverSort);
  if (selectedGenres.length) params.set("genres", selectedGenres.join(","));
  if (selectedTags.length) params.set("tags", selectedTags.join(","));
  return params;
}

function uniqueDiscoverResults(results) {
  const seen = new Set();
  return results.filter((item) => {
    if (seen.has(item.anilist_id)) return false;
    seen.add(item.anilist_id);
    return true;
  });
}

async function loadDiscover({ append = false } = {}) {
  if (append) {
    if (discoverLoading || !discoverPage.hasNextPage || discoverPage.page * DISCOVER_PER_PAGE >= 5000) return;
  } else {
    discoverSeq += 1;
    discoverLoading = false;
  }
  const seq = discoverSeq;
  const pageNum = append ? discoverPage.page + 1 : 1;
  discoverLoading = true;
  discoverPage = append
    ? { ...discoverPage, message: "Loading more titles…" }
    : { results: [], page: 1, hasNextPage: false, message: "Loading AniList…" };
  render();
  try {
    const page = await api(`/api/discover?${discoverParams(pageNum)}`);
    if (seq !== discoverSeq) return;
    const results = uniqueDiscoverResults(append ? [...discoverPage.results, ...page.results] : page.results);
    discoverPage = {
      results,
      page: page.page,
      hasNextPage: Boolean(page.has_next_page) && page.page * DISCOVER_PER_PAGE < 5000,
      message: "",
    };
  } catch (e) {
    if (seq !== discoverSeq) return;
    discoverPage = append
      ? { ...discoverPage, message: e.message }
      : { results: [], page: 1, hasNextPage: false, message: e.message };
  }
  if (seq === discoverSeq) discoverLoading = false;
  render();
}

function showSources() {
  $("dialog-sources").replaceChildren(...selected.sources.map((s) =>
    el("li", {}, el("strong", { textContent: s.provider }), ` ${s.value}`)));
}

function episodeChoices(e) {
  const aired = e.next_airing_episode ? e.next_airing_episode - 1 : e.episodes;
  const count = Math.min(Math.max(aired ?? 0, e.progress + 1, 1), 200);
  return Array.from({ length: count }, (_, i) => i + 1);
}

function open(e) {
  selected = e;
  $("dialog-title").textContent = titleOf(e);
  $("dialog-progress").textContent = `${STATUSES[e.status] ?? e.status}, episode ${progressOf(e)}`;
  $("dialog-link").hidden = !e.site_url;
  if (e.site_url) $("dialog-link").href = e.site_url;
  const next = e.watch_state?.episode || Math.max(e.progress + 1, 1);
  $("dialog-episode").value = next;
  if (e.episodes) $("dialog-episode").max = e.episodes;
  else $("dialog-episode").removeAttribute("max");
  $("dialog-episodes").replaceChildren(...episodeChoices(e).map((n) => {
    const button = el("button", { type: "button", textContent: String(n) });
    button.setAttribute("aria-pressed", String(n === Number(next)));
    button.addEventListener("click", () => {
      $("dialog-episode").value = n;
      $("dialog").close();
      play(e, n, { countdown: true });
    });
    return button;
  }));
  const form = $("source-form");
  form.reset();
  form.provider.replaceChildren(...library.providers.map((p) => el("option", { value: p, textContent: p })));
  const current = e.sources[0];
  if (current) for (const key of ["provider", "kind", "value"]) form[key].value = current[key];
  $("source-error").textContent = "";
  showSources();
  $("dialog").showModal();
}

$("source-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  const form = event.target;
  const submit = form.querySelector("[type=submit]");
  const target = selected;
  submit.disabled = true;
  $("source-error").textContent = "";
  try {
    const saved = await api(`/api/library/${target.anilist_id}/source`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(Object.fromEntries(new FormData(form))),
    });
    target.sources = [saved, ...target.sources.filter((s) => s.provider !== saved.provider)];
    if (selected === target) showSources();
    render();
  } catch (e) {
    $("source-error").textContent = e.message;
  } finally {
    submit.disabled = false;
  }
});

$("dialog-close").addEventListener("click", () => $("dialog").close());
$("dialog").addEventListener("click", (event) => {
  const dialog = $("dialog");
  const rect = dialog.getBoundingClientRect();
  const outside = event.clientX < rect.left || event.clientX > rect.right
    || event.clientY < rect.top || event.clientY > rect.bottom;
  if (outside) dialog.close();
});
$("dialog-play").addEventListener("click", () => {
  const entry = selected;
  const episode = Number($("dialog-episode").value) || 1;
  $("dialog").close();
  if (entry) play(entry, episode, { countdown: true });
});
$("play-countdown-now").addEventListener("click", () => {
  if ($("play-countdown").hidden) return;
  clearPlayCountdown();
});
$("player-back").addEventListener("click", async () => {
  if (history.state?.play) {
    history.back();
    return;
  }
  stopPlayer();
  library = await api("/api/library").catch(() => library);
  render();
});
$("search").addEventListener("input", render);
$("refresh").addEventListener("click", refresh);
$("discover-search").addEventListener("input", scheduleDiscover);
$("discover-chips").addEventListener("click", (event) => {
  const chip = event.target.closest("button[data-sort]");
  if (!chip || chip.dataset.sort === discoverSort) return;
  discoverSort = chip.dataset.sort;
  loadDiscover();
});
$("discover-filters-toggle").addEventListener("click", () => {
  filtersOpen = !filtersOpen;
  render();
  if (filtersOpen) loadDiscoverFilters();
});
$("discover-tag-search").addEventListener("input", render);
$("discover-tags").addEventListener("scroll", () => {
  updateScrollHint($("discover-tags"), $("discover-tag-scroll-hint"), "Scroll the list for more tags", "End of the tag list");
});
$("discover-genres").addEventListener("scroll", () => {
  updateScrollHint($("discover-genres"), $("discover-genre-scroll-hint"), "Scroll for more genres", "End of the genre list");
});
const refreshFilterScrollHints = () => {
  if (!filtersOpen) return;
  updateScrollHint($("discover-genres"), $("discover-genre-scroll-hint"), "Scroll for more genres", "End of the genre list");
  updateScrollHint($("discover-tags"), $("discover-tag-scroll-hint"), "Scroll the list for more tags", "End of the tag list");
};
window.addEventListener("resize", () => {
  refreshFilterScrollHints();
  schedulePosterPillFit();
});
document.fonts?.ready?.then(schedulePosterPillFit);
new ResizeObserver(schedulePosterPillFit).observe($("grid"));
new ResizeObserver(schedulePosterPillFit).observe($("discover-grid"));
new ResizeObserver(refreshFilterScrollHints).observe($("discover-genres"));
new ResizeObserver(refreshFilterScrollHints).observe($("discover-tags"));
$("discover-clear").addEventListener("click", () => {
  selectedGenres = [];
  selectedTags = [];
  scheduleDiscover();
  render();
});

for (const group of [$("dialog-lang"), $("player-lang"), $("series-lang")]) {
  group.addEventListener("click", (event) => {
    const button = event.target.closest("button[data-lang]");
    if (!button || button.dataset.lang === lang) return;
    setLang(button.dataset.lang, true);
    if (playing && group.id === "player-lang") play(playing, episodeValue());
  });
}

$("player-episode").addEventListener("change", () => {
  if (playing) play(playing, episodeValue());
});

function rememberPlaybackHistory(entry) {
  const path = location.pathname.startsWith("/series/")
    ? location.pathname
    : `/series/${entry.anilist_id}`;
  const state = { play: true, series: entry.anilist_id };
  if (history.state?.play) history.replaceState(state, "", path);
  else history.pushState(state, "", path);
}

function clearPlaybackHistory() {
  if (!history.state?.play) return;
  const series = history.state.series;
  history.replaceState(series ? { series } : null, "", series ? `/series/${series}` : location.pathname);
}

function leavePlayback(keepHistory = false) {
  if ($("player").hidden) return;
  if (playMode === "hls") postProgress(false);
  if (playMode === "embed" && playing && !embedCompleted) postEmbedProgress(false);
  cleanupPlayback();
  playing = null;
  $("player").hidden = true;
  if (!keepHistory) clearPlaybackHistory();
}

function stopPlayer() {
  if (playMode === "hls") postProgress(false);
  if (playMode === "embed" && playing && !embedCompleted) postEmbedProgress(false);
  cleanupPlayback();
  playing = null;
  $("player").hidden = true;
  $("settings-view").hidden = true;
  $("airing-view").hidden = true;
  clearPlaybackHistory();
  if (seriesPage) {
    $("series-view").hidden = false;
    $("library-view").hidden = true;
    openSeries(seriesPage.anilist_id, false);
  } else {
    $("library-view").hidden = false;
    if (view === "discover") loadDiscover();
  }
}

function clearPlayCountdown() {
  if (countdownTimer) {
    clearInterval(countdownTimer);
    countdownTimer = 0;
  }
  holdAutoplay = false;
  const overlay = $("play-countdown");
  if (overlay) {
    overlay.hidden = true;
    overlay.classList.remove("running");
  }
  const blur = $("play-blur");
  if (blur) blur.hidden = true;
  $("stage")?.classList.remove("countdown-on");
  const resolve = countdownResolve;
  countdownResolve = null;
  if (resolve) resolve();
}

function countdownSeconds() {
  const secs = Number(me?.countdown_secs);
  return Number.isInteger(secs) && secs >= 1 && secs <= 59 ? secs : 5;
}

function playbackCountdownOn() {
  return me?.playback_countdown !== false;
}

function nextEpisodeCountdownOn() {
  return me?.next_episode_countdown !== false;
}

function countdownSecondsEnabled() {
  return playbackCountdownOn() || nextEpisodeCountdownOn();
}

function startPlayCountdown(episode, mode = "start") {
  clearPlayCountdown();
  holdAutoplay = true;
  let left = countdownSeconds();
  const next = mode === "next";
  const label = String(episode).padStart(2, "0");
  $("play-countdown-label").textContent = next ? "Playing next episode in" : `Episode ${label}`;
  $("play-countdown-value").textContent = String(left);
  $("play-countdown-hint").textContent = next ? `Episode ${label}` : "Starting soon";
  $("embed").hidden = true;
  $("video").hidden = false;
  $("stage").hidden = false;
  $("stage").classList.add("countdown-on");
  $("play-blur").hidden = false;
  const overlay = $("play-countdown");
  overlay.style.setProperty("--countdown-duration", `${left}s`);
  overlay.classList.remove("running");
  overlay.hidden = false;
  void overlay.offsetWidth;
  overlay.classList.add("running");
  return new Promise((resolve) => {
    countdownResolve = resolve;
    countdownTimer = setInterval(() => {
      left -= 1;
      if (left <= 0) {
        clearPlayCountdown();
        return;
      }
      $("play-countdown-value").textContent = String(left);
    }, 1000);
  });
}

function followingEpisode(entry, episode) {
  const next = Number(episode) + 1;
  if (!Number.isFinite(next) || next < 2) return null;
  const series = seriesPage && seriesPage.anilist_id === entry?.anilist_id ? seriesPage : entry;
  const aired = series?.next_airing_episode ? series.next_airing_episode - 1 : series?.episodes;
  if (Number.isFinite(aired) && next > aired) return null;
  return next;
}

async function finishEpisode() {
  if (episodeFinished || !playing || $("player").hidden) return;
  episodeFinished = true;
  const entry = playing;
  const episode = episodeValue();
  const seq = playSeq;
  const video = $("video");
  video.onpause = null;
  video.onended = null;
  if (progressTimer) {
    clearInterval(progressTimer);
    progressTimer = 0;
  }
  video.pause();
  if (playMode === "hls") await postProgress(true);
  else if (playMode === "embed") await postEmbedProgress(true);
  if (seq !== playSeq || playing !== entry || $("player").hidden) return;
  const next = followingEpisode(entry, episode);
  if (!next) return;
  if (nextEpisodeCountdownOn()) {
    await startPlayCountdown(next, "next");
    if (seq !== playSeq || playing !== entry || $("player").hidden) return;
  }
  play(entry, next);
}

function requestAutoplay() {
  if (holdAutoplay || $("player").hidden) return;
  $("video").play().catch(() => {});
}

function cleanupPlayback() {
  playSeq += 1;
  clearPlayCountdown();
  if (progressTimer) {
    clearInterval(progressTimer);
    progressTimer = 0;
  }
  if (embedListener) {
    window.removeEventListener("message", embedListener);
    embedListener = null;
  }
  if (hls) {
    hls.destroy();
    hls = null;
  }
  const video = $("video");
  video.pause();
  video.onerror = null;
  video.onpause = null;
  video.onended = null;
  video.removeAttribute("src");
  for (const track of [...video.querySelectorAll("track")]) track.remove();
  video.load();
  resetPlayer();
  $("embed").removeAttribute("src");
  $("embed").hidden = true;
  $("video").hidden = true;
  $("override-form").hidden = true;
  $("player-diag-wrap").hidden = true;
  playMode = null;
  allowedOrigin = null;
  episodeFinished = false;
}

function episodeValue() {
  const n = Number($("player-episode").value);
  return Number.isFinite(n) && n >= 1 ? Math.floor(n) : 1;
}

async function postProgress(completed) {
  if (!playing || playMode !== "hls") return;
  const video = $("video");
  const position = Number.isFinite(video.currentTime) ? video.currentTime : 0;
  const duration = Number.isFinite(video.duration) ? video.duration : null;
  if (!completed && position === lastPosted) return;
  lastPosted = position;
  await sendProgress({
    anilist_id: playing.anilist_id,
    episode: episodeValue(),
    position_secs: position,
    duration_secs: duration,
    completed,
  });
}

async function postEmbedProgress(completed, position = embedPosition) {
  if (!playing) return;
  const body = completed
    ? { anilist_id: playing.anilist_id, ep: episodeValue(), completed: true }
    : { anilist_id: playing.anilist_id, ep: episodeValue(), position_sec: position };
  await sendProgress(body);
}

async function sendProgress(body) {
  try {
    const result = await api("/api/progress", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
    });
    playing.watch_state = result.watch_state;
    if (result.completed) {
      playing.progress = Math.max(playing.progress, episodeValue());
      render();
      $("player-sync").hidden = false;
      $("player-sync").textContent = result.sync_queued
        ? "Episode saved locally and queued for AniList."
        : "Episode saved locally. Connect AniList to sync progress.";
    }
  } catch (e) {
    $("player-sync").hidden = false;
    $("player-sync").textContent = e.message;
  }
}

function showOverride() {
  $("override-form").hidden = false;
  $("override-form").provider.replaceChildren(
    ...library.providers.map((p) => el("option", { value: p, textContent: p })),
  );
  $("override-error").textContent = "";
  $("player-error").textContent = "";
}

async function play(entry, episode = episodeValue(), { countdown = false } = {}) {
  const resume = playing === entry;
  if (!resume && playing) {
    if (playMode === "hls") postProgress(false);
    if (playMode === "embed" && !embedCompleted) postEmbedProgress(false);
    cleanupPlayback();
  } else if (resume) {
    if (!episodeFinished) {
      if (playMode === "hls") postProgress(false);
      if (playMode === "embed" && !embedCompleted) postEmbedProgress(false);
    }
    cleanupPlayback();
  }
  const seq = ++playSeq;
  clearPlayCountdown();
  const countdownDone = countdown && playbackCountdownOn() ? startPlayCountdown(episode) : Promise.resolve();
  playing = entry;
  lastPosted = -1;
  lastEmbedPost = 0;
  embedPosition = 0;
  embedCompleted = false;
  episodeFinished = false;
  hideAppViews();
  $("player").hidden = false;
  setAppNav(Boolean(library.account));
  $("player-title").textContent = titleOf(entry);
  $("player-error").textContent = "";
  $("player-sync").hidden = true;
  $("player-episode").value = episode;
  if (entry.episodes) $("player-episode").max = entry.episodes;
  else $("player-episode").removeAttribute("max");
  rememberPlaybackHistory(entry);
  setLang(lang);

  const query = new URLSearchParams({
    anilist_id: entry.anilist_id,
    ep: episode,
    lang,
  });
  const { response, body } = await request(`/api/play?${query}`);
  if (seq !== playSeq) return;
  if (response.status === 404 && body?.code === "SOURCE_NOT_FOUND") {
    clearPlayCountdown();
    showOverride();
    return;
  }
  if (!response.ok) {
    clearPlayCountdown();
    $("player-error").textContent = body?.message ?? `Playback lookup failed (${response.status}).`;
    return;
  }

  playMode = body.mode;
  allowedOrigin = body.allowed_origin;
  if (body.mode === "embed") {
    await countdownDone;
    if (seq !== playSeq) return;
    startEmbed(body);
    return;
  }
  await startHls(entry, body, query);
  if (seq !== playSeq) return;
  await countdownDone;
  if (seq !== playSeq) return;
  requestAutoplay();
}

function embedOriginAllowed(origin, play) {
  if (allowedOrigin && origin === allowedOrigin) return true;
  try {
    return Boolean(play?.url) && origin === new URL(play.url).origin;
  } catch {
    return false;
  }
}

function startEmbed(play) {
  $("video").hidden = true;
  $("stage").hidden = true;
  $("player-diag-wrap").hidden = true;
  const frame = $("embed");
  frame.hidden = false;
  frame.src = play.url;
  embedListener = (event) => {
    if (!embedOriginAllowed(event.origin, play)) return;
    let data = event.data ?? {};
    if (typeof data === "string") {
      try { data = JSON.parse(data); } catch { return; }
    }
    const kind = String(data.event ?? data.type ?? data.action ?? "").toLowerCase();
    if (kind === "time" || kind === "timeupdate" || kind === "progress") {
      if (embedCompleted) return;
      const position = Number(data.position_sec ?? data.position_secs ?? data.position ?? data.currentTime ?? data.time);
      if (!Number.isFinite(position) || position < 0) return;
      embedPosition = position;
      const now = Date.now();
      if (now - lastEmbedPost < EMBED_THROTTLE_MS) return;
      lastEmbedPost = now;
      postEmbedProgress(false, position);
    } else if (kind === "complete" || kind === "ended" || kind === "finish") {
      if (embedCompleted) return;
      embedCompleted = true;
      finishEpisode();
    }
  };
  window.addEventListener("message", embedListener);
}

async function startHls(entry, play, query) {
  $("embed").hidden = true;
  $("video").hidden = false;
  $("player-diag-wrap").hidden = false;
  $("player-diag").textContent = "Checking the source…";
  try {
    const diag = await api(`/api/stream/diag?${query}&provider=${encodeURIComponent(play.provider)}`);
    $("player-diag").textContent = JSON.stringify(diag, null, 2);
    if (!diag.ok) {
      clearPlayCountdown();
      $("player-error").textContent = diag.message ?? "The proxy could not open this source.";
      $("player-diag-wrap").open = true;
      return;
    }
    const manifest = play.url;
    const video = $("video");
    preparePlayer(play);
    video.onerror = () => {
      $("player-error").textContent = "Playback failed. See proxy diagnostics.";
      $("player-diag-wrap").open = true;
    };
    if (diag.kind === "hls") {
      if (window.Hls?.isSupported()) {
        hls = new window.Hls({ enableWorker: false });
        hls.loadSource(manifest);
        hls.attachMedia(video);
        hls.on(window.Hls.Events.MANIFEST_PARSED, () => requestAutoplay());
        hls.on(window.Hls.Events.ERROR, (_event, data) => {
          if (!data.fatal) return;
          $("player-error").textContent = data.details
            ? `Playback failed (${data.details}). See proxy diagnostics.`
            : "Playback failed. See proxy diagnostics.";
          $("player-diag-wrap").open = true;
        });
      } else if (video.canPlayType("application/vnd.apple.mpegurl")) {
        video.src = manifest;
        requestAutoplay();
      } else {
        clearPlayCountdown();
        $("player-error").textContent = "This browser cannot play HLS.";
        return;
      }
    } else {
      video.src = manifest;
      requestAutoplay();
    }
    $("player-diag-wrap").open = false;
    const resume = entry.watch_state;
    if (resume && resume.episode === episodeValue() && resume.position_secs > 0) {
      video.addEventListener("loadedmetadata", () => {
        if (resume.position_secs < (video.duration || Infinity)) video.currentTime = resume.position_secs;
      }, { once: true });
    }
    video.onpause = () => postProgress(false);
    video.onended = () => finishEpisode();
    progressTimer = setInterval(() => postProgress(false), 15000);
  } catch (e) {
    clearPlayCountdown();
    $("player-error").textContent = e.message;
    $("player-diag").textContent = e.message;
  }
}

$("override-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  if (!playing) return;
  const form = event.target;
  const submit = form.querySelector("[type=submit]");
  submit.disabled = true;
  $("override-error").textContent = "";
  try {
    const seriesId = form.provider_series_id.value.trim();
    const url = form.url.value.trim();
    if (!seriesId && !url) throw new Error("Enter a catalog series ID or a URL.");
    if (seriesId) {
      await api(`/api/library/${playing.anilist_id}/series`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ provider_series_id: seriesId }),
      });
    }
    if (url) {
      await api(`/api/library/${playing.anilist_id}/override`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          provider: form.provider.value,
          mode: form.mode.value,
          url,
          scope: form.scope.value,
          episode: episodeValue(),
        }),
      });
    }
    await play(playing, episodeValue());
  } catch (e) {
    $("override-error").textContent = e.message;
  } finally {
    submit.disabled = false;
  }
});

window.addEventListener("pagehide", () => {
  if (playMode === "hls") postProgress(false);
  if (playMode === "embed" && !embedCompleted) postEmbedProgress(false);
  cleanupPlayback();
});

async function refresh() {
  $("refresh").disabled = true;
  notice("Refreshing your AniList library…");
  try {
    library = await api("/api/library/refresh", { method: "POST" });
    notice("");
  } catch (e) {
    notice(e.message, true);
    library = await api("/api/library").catch(() => library);
  } finally {
    $("refresh").disabled = false;
    render();
  }
}

const SOURCE_LABELS = {
  ORIGINAL: "Original",
  MANGA: "Manga",
  LIGHT_NOVEL: "Light Novel",
  VISUAL_NOVEL: "Visual Novel",
  VIDEO_GAME: "Video Game",
  OTHER: "Other",
  NOVEL: "Novel",
  DOUJINSHI: "Doujinshi",
  ANIME: "Anime",
  WEB_NOVEL: "Web Novel",
  LIVE_ACTION: "Live Action",
  GAME: "Game",
  COMIC: "Comic",
  MULTIMEDIA_PROJECT: "Multimedia Project",
  PICTURE_BOOK: "Picture Book",
};

const seriesTitle = (e) => e.title_english || e.title_user_preferred || e.title_romaji || `AniList #${e.anilist_id}`;

function prettyEnum(value) {
  return value ? value.toLowerCase().split("_").map((part) => part[0].toUpperCase() + part.slice(1)).join(" ") : "";
}

const FORMAT_LABELS = {
  TV: "TV",
  TV_SHORT: "TV Short",
  MOVIE: "Movie",
  SPECIAL: "Special",
  OVA: "OVA",
  ONA: "ONA",
  MUSIC: "Music",
};

const formatLabel = (value) => FORMAT_LABELS[value] ?? prettyEnum(value);

function playTarget(series) {
  return {
    anilist_id: series.anilist_id,
    title_english: series.title_english,
    title_romaji: series.title_romaji,
    episodes: series.episodes,
    next_airing_episode: series.next_airing_episode,
    progress: series.progress ?? 0,
    watch_state: library.entries.find((e) => e.anilist_id === series.anilist_id)?.watch_state ?? null,
  };
}

function episodeTotal(series) {
  const aired = series.next_airing_episode ? series.next_airing_episode - 1 : series.episodes;
  return Math.min(Math.max(aired ?? 0, (series.progress ?? 0) + 1, 1), 1200);
}

function showSeriesShell() {
  $("library-view").hidden = true;
  $("player").hidden = true;
  $("settings-view").hidden = true;
  $("series-view").hidden = false;
  document.body.classList.add("series-open");
  setAppNav(Boolean(library.account));
}

const RELATION_ORDER = ["SOURCE", "PREQUEL", "SEQUEL", "PARENT", "SIDE_STORY", "SPIN_OFF", "ADAPTATION", "ALTERNATIVE", "SUMMARY", "CHARACTER", "OTHER"];

async function openSeries(anilistId, push = true) {
  closeListDialog();
  if (!location.pathname.startsWith("/series/")) {
    seriesReturn = view === "discover" ? "discover" : view === "airing" ? "airing" : "library";
  }
  if (push) history.pushState({ series: anilistId }, "", `/series/${anilistId}`);
  showSeriesShell();
  $("series-title").textContent = "Loading…";
  try {
    seriesPage = await api(`/api/series/${anilistId}`);
    renderSeries();
  } catch (e) {
    notice(e.message, true);
    closeSeries();
  }
}

function renderSeries() {
  const series = seriesPage;
  if (!series) return;
  showSeriesShell();
  const banner = series.banner_url || series.cover_url;
  $("series-banner").style.backgroundImage = banner ? `url("${banner}")` : "";
  $("series-cover").src = series.cover_url || "";
  $("series-cover").hidden = !series.cover_url;
  const seriesFriend = $("series-friend");
  const watchedBy = friendsFor(series.anilist_id);
  seriesFriend.hidden = watchedBy.length === 0;
  seriesFriend.removeAttribute("title");
  seriesFriend.setAttribute("aria-label", watchedBy.length ? friendLabel(watchedBy) : "");
  $("series-friend-count").textContent = watchedBy.length ? String(watchedBy.length) : "";
  const friendList = $("series-friend-list");
  friendList.hidden = watchedBy.length === 0;
  $("series-friend-names").replaceChildren(...watchedBy.map((friend) =>
    el("li", { textContent: friend.name })));
  $("series-share").hidden = !me?.anilist || me.anilist.expired;
  $("series-title").textContent = seriesTitle(series);
  const main = seriesTitle(series);
  const romaji = series.title_romaji;
  $("series-romaji").hidden = !romaji || romaji === main;
  $("series-romaji").textContent = romaji || "";
  const season = [prettyEnum(series.season), series.season_year].filter(Boolean).join(" ");
  const badges = [
    formatLabel(series.format),
    MEDIA_STATUS[series.status] ?? prettyEnum(series.status),
    series.episodes != null ? `${series.episodes} EPS` : null,
    season ? season.toUpperCase() : null,
    series.average_score != null ? `★ ${(series.average_score / 10).toFixed(1)}/10` : null,
    series.popularity != null ? `Popularity: ${series.popularity.toLocaleString()}` : null,
  ].filter(Boolean);
  $("series-badges").replaceChildren(...badges.map((text) => {
    const badge = el("span", { textContent: text });
    if (text.startsWith("★")) badge.className = "score";
    return badge;
  }));
  const progress = series.progress ?? 0;
  const total = series.episodes ?? "?";
  $("series-progress").textContent = `List progress: ${progress} / ${total}`;
  const meta = [
    series.studios?.length ? `Studio: ${series.studios.join(", ")}` : null,
    series.source ? `Source: ${SOURCE_LABELS[series.source] ?? prettyEnum(series.source)}` : null,
    series.genres?.length ? `Genres: ${series.genres.join(", ")}` : null,
    series.duration != null ? `${series.duration} min` : null,
  ].filter(Boolean);
  $("series-meta").textContent = meta.join("  ·  ");
  $("series-watch").textContent = `Watch Ep ${String(Math.max(progress + 1, 1)).padStart(2, "0")}`;
  const listed = Boolean(series.in_library && series.list_status);
  $("series-add").hidden = listed || !library.account;
  $("series-add").disabled = !library.account;
  $("series-status-wrap").hidden = !listed;
  $("series-plus").hidden = !listed;
  $("series-minus").hidden = !listed;
  const status = $("series-status");
  const current = series.list_status || "PLANNING";
  status.replaceChildren(...LIST_CHOICES.map(([value, label]) =>
    el("option", { value, textContent: label, selected: value === current })));
  if (series.list_status && !LIST_CHOICES.some(([value]) => value === series.list_status)) {
    status.prepend(el("option", { value: series.list_status, textContent: STATUSES[series.list_status] ?? series.list_status, selected: true }));
  }
  status.disabled = !library.account;
  $("series-plus").disabled = !library.account;
  $("series-minus").disabled = !library.account || progress <= 0;
  $("series-anilist").href = series.site_url || "#";
  $("series-anilist").textContent = "AniList ↗";
  $("series-anilist").hidden = !series.site_url;
  setLang(lang);
  const next = Math.max(progress + 1, 1);
  $("series-episode-grid").replaceChildren(...Array.from({ length: episodeTotal(series) }, (_, i) => {
    const n = i + 1;
    const button = el("button", { type: "button", textContent: String(n).padStart(2, "0") });
    button.classList.toggle("watched", n <= progress);
    button.classList.toggle("unwatched", n > progress);
    button.classList.toggle("next", n === next);
    button.addEventListener("click", () => play(playTarget(series), n, { countdown: true }));
    return button;
  }));
  const synopsis = series.description || "No synopsis.";
  $("series-synopsis").textContent = synopsis;
  $("series-synopsis").classList.toggle("clamped", synopsis.length > 280);
  $("series-synopsis-more").hidden = synopsis.length <= 280;
  $("series-synopsis-more").textContent = "Show more";
  $("series-genres").replaceChildren(...(series.genres ?? []).map((genre) => el("span", { className: "series-chip", textContent: genre })));
  const relations = [...(series.relations ?? [])].sort((a, b) => {
    const rank = (value) => {
      const index = RELATION_ORDER.indexOf(value);
      return index === -1 ? RELATION_ORDER.length : index;
    };
    return rank(a.relation_type) - rank(b.relation_type);
  });
  $("series-relations").replaceChildren(...relations.map((rel) => {
    const title = rel.title_english || rel.title_user_preferred || rel.title_romaji || `AniList #${rel.anilist_id}`;
    const kind = prettyEnum(rel.relation_type);
    const format = formatLabel(rel.format);
    const status = MEDIA_STATUS[rel.status] ?? prettyEnum(rel.status);
    const episodes = rel.episodes ?? (rel.next_airing_episode > 1 ? rel.next_airing_episode - 1 : null);
    const countLabel = episodes != null ? `Eps. ${episodes}` : (rel.chapters != null ? String(rel.chapters) : null);
    const cover = poster(rel.cover_url);
    if (rel.media_type === "ANIME") paintFriendMark(cover, rel.anilist_id);
    const body = [
      cover,
      el("span", { className: "relation-body" },
        el("span", { className: "relation-line" },
          el("span", { className: "title", textContent: title }),
          ...(rel.average_score != null ? [el("span", { className: "relation-score", textContent: `★ ${(rel.average_score / 10).toFixed(1)}` })] : [])),
        el("span", { className: "muted", textContent: format ? `${kind}: ${format}` : kind }),
        el("span", { className: "relation-line" },
          el("span", { className: "muted", textContent: status ? `Status: ${status}` : "" }),
          ...(countLabel != null ? [el("span", { className: "relation-count", textContent: countLabel })] : []))),
    ];
    if (rel.media_type === "ANIME") {
      const button = el("button", { type: "button", className: "relation-card" }, ...body);
      button.addEventListener("click", () => openSeries(rel.anilist_id));
      return el("li", {}, button);
    }
    const link = el("a", { className: "relation-card", href: rel.site_url || "#", target: "_blank", rel: "noopener noreferrer" }, ...body);
    return el("li", {}, link);
  }));
}

async function saveSeriesEntry(status, progress) {
  if (!seriesPage || !library.account) return;
  const body = { anilist_id: seriesPage.anilist_id, status };
  if (progress != null) body.progress = progress;
  const saved = await api("/api/library/entry", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });
  library = await api("/api/library");
  seriesPage.list_status = saved.entry.status;
  seriesPage.progress = saved.entry.progress;
  seriesPage.in_library = true;
  renderSeries();
}

function closeListDialog() {
  const dialog = $("list-dialog");
  if (dialog.open) dialog.close();
}

function openListDialog() {
  if (!seriesPage || !library.account) return;
  $("list-dialog-series").textContent = seriesTitle(seriesPage);
  $("list-dialog-error").textContent = "";
  $("list-dialog-choices").replaceChildren(...LIST_CHOICES.map(([value, label]) => {
    const button = el("button", { type: "button", textContent: label });
    button.addEventListener("click", () => addSeriesToList(value, button));
    return button;
  }));
  $("list-dialog").showModal();
}

async function addSeriesToList(status, button) {
  if (!seriesPage) return;
  const title = seriesTitle(seriesPage);
  const buttons = [...$("list-dialog-choices").querySelectorAll("button")];
  for (const choice of buttons) choice.disabled = true;
  $("list-dialog-error").textContent = "";
  try {
    await saveSeriesEntry(status, null);
    closeListDialog();
    notice(`Added ${title} to ${STATUSES[status] ?? status}.`);
  } catch (e) {
    $("list-dialog-error").textContent = e.message;
    for (const choice of buttons) choice.disabled = false;
    if (button) button.focus();
  }
}

function leaveSeriesUrl() {
  if (location.pathname.startsWith("/series/")) history.pushState(null, "", "/");
}

function closeSeries() {
  closeListDialog();
  seriesPage = null;
  $("series-view").hidden = true;
  document.body.classList.remove("series-open");
  $("library-view").hidden = false;
  leaveSeriesUrl();
  if (seriesReturn === "discover") {
    view = "discover";
    render();
    loadDiscoverFilters();
    loadDiscover();
  } else {
    view = "library";
    render();
  }
}

function closeShareDialog() {
  const dialog = $("share-dialog");
  if (dialog.open) dialog.close();
}

function openShareDialog() {
  if (!seriesPage) return;
  $("share-dialog-series").textContent = seriesTitle(seriesPage);
  $("share-dialog-error").textContent = friendsError;
  const friends = friendsState.friends ?? [];
  $("share-dialog-empty").hidden = friends.length > 0;
  $("share-friend").replaceChildren(...friends.map((friend) =>
    el("option", { value: String(friend.id), textContent: friend.name })));
  $("share-friend").disabled = friends.length === 0;
  const link = seriesPage.site_url ? ` ${seriesPage.site_url}` : "";
  $("share-message").value = `Have you seen ${seriesTitle(seriesPage)}?${link}`;
  $("share-message").disabled = friends.length === 0;
  $("share-send").disabled = friends.length === 0;
  $("share-dialog").showModal();
  if (friends.length) $("share-friend").focus();
}

$("series-share").addEventListener("click", openShareDialog);
$("share-dialog-close").addEventListener("click", closeShareDialog);
$("share-dialog").addEventListener("click", (event) => {
  const dialog = $("share-dialog");
  const rect = dialog.getBoundingClientRect();
  const outside = event.clientX < rect.left || event.clientX > rect.right
    || event.clientY < rect.top || event.clientY > rect.bottom;
  if (outside) closeShareDialog();
});
$("share-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  const send = $("share-send");
  send.disabled = true;
  $("share-dialog-error").textContent = "";
  try {
    await api("/api/friends/message", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        recipient_id: Number($("share-friend").value),
        message: $("share-message").value,
      }),
    });
    closeShareDialog();
    notice("Message sent on AniList.");
  } catch (error) {
    $("share-dialog-error").textContent = error.message;
  } finally {
    send.disabled = (friendsState.friends ?? []).length === 0;
  }
});
$("series-back").addEventListener("click", closeSeries);
$("series-add").addEventListener("click", openListDialog);
$("list-dialog-close").addEventListener("click", closeListDialog);
$("list-dialog").addEventListener("click", (event) => {
  const dialog = $("list-dialog");
  const rect = dialog.getBoundingClientRect();
  const outside = event.clientX < rect.left || event.clientX > rect.right
    || event.clientY < rect.top || event.clientY > rect.bottom;
  if (outside) closeListDialog();
});
$("series-synopsis-more").addEventListener("click", () => {
  const open = $("series-synopsis").classList.toggle("clamped");
  $("series-synopsis-more").textContent = open ? "Show more" : "Show less";
});
$("series-watch").addEventListener("click", () => {
  if (seriesPage) play(playTarget(seriesPage), Math.max((seriesPage.progress ?? 0) + 1, 1), { countdown: true });
});
$("series-plus").addEventListener("click", async () => {
  if (!seriesPage) return;
  const next = (seriesPage.progress ?? 0) + 1;
  try {
    await saveSeriesEntry(seriesPage.list_status || "CURRENT", next);
  } catch (e) {
    notice(e.message, true);
  }
});
$("series-minus").addEventListener("click", async () => {
  if (!seriesPage) return;
  try {
    await saveSeriesEntry(seriesPage.list_status || "CURRENT", Math.max((seriesPage.progress ?? 0) - 1, 0));
  } catch (e) {
    notice(e.message, true);
  }
});
$("series-status").addEventListener("change", async () => {
  if (!seriesPage) return;
  try {
    await saveSeriesEntry($("series-status").value, seriesPage.in_library ? seriesPage.progress : null);
  } catch (e) {
    notice(e.message, true);
    renderSeries();
  }
});
window.addEventListener("popstate", () => {
  const leftPlayer = !$("player").hidden;
  if (leftPlayer) leavePlayback(true);
  $("settings-view").hidden = true;
  const match = location.pathname.match(/^\/series\/(\d+)$/);
  if (match) openSeries(Number(match[1]), false);
  else {
    closeListDialog();
    seriesPage = null;
    $("series-view").hidden = true;
    document.body.classList.remove("series-open");
    if (seriesReturn === "airing" || view === "airing") {
      view = "airing";
      $("library-view").hidden = true;
      $("airing-view").hidden = false;
      loadAiring();
    } else {
      $("airing-view").hidden = true;
      $("library-view").hidden = false;
      render();
    }
  }
  if (leftPlayer) {
    api("/api/library").then((next) => {
      library = next;
      render();
    }).catch(() => {});
  }
});

function showFactoryReset(open) {
  $("factory-reset-offer").hidden = open;
  $("factory-reset-form").hidden = !open;
  $("user-select-title").hidden = open;
  $("factory-reset-error").textContent = "";
  $("factory-reset-confirm").value = "";
  syncFactoryResetButton();
  $("user-list").hidden = open;
  $("user-empty").hidden = open || users.users.length > 0;
  $("login-form").hidden = true;
  $("recover-form").hidden = true;
  $("add-user-form").hidden = true;
  $("add-account").hidden = open;
  $("recover-anilist-form").hidden = open || !users.anilist_recovery;
  if (open) $("factory-reset-confirm").focus();
}

function renderUsers() {
  showFactoryReset(false);
  $("user-list").replaceChildren(...users.users.map((user) => {
    const label = user.anilist_linked === false ? "Reconnect AniList" : user.username;
    const button = el("button", { type: "button" }, avatarNode(user), el("strong", { textContent: user.username }));
    if (user.anilist_linked === false) {
      button.append(el("span", { className: "muted", textContent: label }));
    }
    button.addEventListener("click", () => promptLogin(user));
    return el("li", {}, button);
  }));
  $("user-empty").hidden = users.users.length > 0;
  $("login-form").hidden = true;
  $("add-user-form").hidden = true;
  $("recover-form").hidden = true;
  $("user-list").hidden = false;
  $("add-account").hidden = false;
  renderAnilistRecovery();
}

function renderAnilistRecovery() {
  const open = !!users.anilist_recovery || !!users.credential_retry;
  $("recover-anilist-form").hidden = !open;
  if (!open) return;
  $("recover-redirect").textContent = users.redirect_uri || "";
  $("recover-client-id").value = users.client_id || "";
  $("recover-client-secret").value = "";
  $("recover-secret-hint").hidden = !users.client_secret_set;
  $("recover-anilist-error").textContent = "";
}

function showUserSelect() {
  seriesPage = null;
  me = null;
  friendsState = { friends: [], watched: {} };
  friendsError = "";
  closeShareDialog();
  hideAppViews();
  $("user-select").hidden = false;
  $("refresh").hidden = true;
  $("switch-user").hidden = true;
  $("settings-open").hidden = true;
  $("user-menu").hidden = true;
  $("notify-bell").hidden = true;
  closeNotifyPop();
  setAppNav(false);
  $("account").textContent = "Choose an account";
  renderUsers();
}

function promptLogin(user) {
  sessionStorage.removeItem("media_svc_pick_user");
  loginUser = user;
  $("user-list").hidden = true;
  $("add-account").hidden = true;
  $("recover-anilist-form").hidden = true;
  if (user.anilist_linked === false) {
    location.href = "/auth/anilist/start";
    return;
  }
  if (!user.pin_set) {
    api("/api/login", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ user_id: user.id, remember: false }),
    }).then(async (session) => {
      users = await api("/api/users");
      if (!users.onboarding_complete) {
        setup = await api("/api/setup");
        me = session.account;
        showWizard(1);
        return;
      }
      showSplash(session.account);
    }).catch((e) => notice(e.message, true));
    return;
  }
  $("login-form").hidden = false;
  $("recover-form").hidden = true;
  $("login-name").textContent = user.username;
  $("login-password").value = "";
  $("login-error").textContent = "";
  $("login-recover").hidden = !user.totp_bound;
  $("login-password").focus();
}

let totpNext = null;
let totpFromSettings = false;

function showTotpOffer(next, fromSettings = false) {
  totpNext = next;
  totpFromSettings = fromSettings;
  hideAppViews();
  setAppNav(false);
  $("totp-setup").hidden = false;
  $("totp-setup-title").textContent = fromSettings ? "Bind authenticator" : "Optional PIN recovery";
  $("totp-offer").hidden = false;
  $("totp-enroll").hidden = true;
  $("totp-skip").textContent = fromSettings ? "Cancel" : "Skip";
  $("totp-error").textContent = "";
  $("totp-offer-error").textContent = "";
  $("totp-code").value = "";
  $("totp-pin-label").hidden = !me?.pin_set;
  $("totp-current-pin").value = "";
}

async function startTotpEnroll(currentPin = "") {
  const started = await api("/api/totp/start", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: "{}",
  });
  $("totp-secret").textContent = started.secret;
  $("totp-otpauth").href = started.otpauth_url;
  renderTotpQr(started.otpauth_url);
  $("totp-offer").hidden = true;
  $("totp-pin-label").hidden = true;
  $("totp-enroll").hidden = false;
  $("totp-enroll-pin-label").hidden = !me?.pin_set;
  $("totp-enroll-pin").value = currentPin;
  $("totp-code").value = "";
  $("totp-error").textContent = "";
  if (me?.pin_set && !currentPin) $("totp-enroll-pin").focus();
  else $("totp-code").focus();
}

function finishTotp() {
  const next = totpNext;
  totpNext = null;
  $("totp-setup").hidden = true;
  if (next) next();
}

function renderTotpQr(otpauthUrl, img = $("totp-qr")) {
  img.hidden = true;
  img.removeAttribute("src");
  if (typeof qrcode !== "function" || !otpauthUrl) return;
  try {
    const qr = qrcode(0, "M");
    qr.addData(otpauthUrl);
    qr.make();
    img.src = qr.createDataURL(6, 4);
    img.hidden = false;
  } catch {
    img.hidden = true;
  }
}

async function afterAccountReady(account, next) {
  if (account) me = account;
  if (account && !account.totp_bound) showTotpOffer(next);
  else next();
}

function showPinSetup(account) {
  me = account;
  hideAppViews();
  setAppNav(false);
  $("user-select").hidden = false;
  $("user-list").hidden = true;
  $("login-form").hidden = true;
  $("add-account").hidden = true;
  $("add-user-form").hidden = false;
  $("add-user-name").textContent = account.username;
  $("add-password").value = "";
  $("add-user-error").textContent = "";
  $("account").textContent = account.username;
  syncRememberMe();
  $("add-password").focus();
}

async function enterApp() {
  hideAppViews();
  library = await api("/api/library");
  me = library.account;
  setLang(me?.audio_lang || "sub");
  view = "library";
  status = "CURRENT";
  $("airing-view").hidden = true;
  $("library-view").hidden = false;
  setAppNav(true);
  render();
  loadNotifications();
  loadFriends();
  checkForUpdateBanner();
  if (me?.anilist?.expired) {
    notice("This AniList connection expired. Open Settings to link it again.", true);
  } else if (me?.anilist && (library.library_source !== "anilist"
      || (library.entries.length > 0 && library.entries.every((entry) => entry.media_status == null)))) {
    await refresh();
  }
  const seriesMatch = location.pathname.match(/^\/series\/(\d+)$/);
  const seriesId = pendingSeries ?? (seriesMatch ? Number(seriesMatch[1]) : null);
  pendingSeries = null;
  if (seriesId) await openSeries(seriesId, false);
}

function showSplash(account) {
  hideAppViews();
  me = account;
  const greeting = account.welcome_seen ? "Welcome back" : "Welcome";
  $("splash-text").textContent = `${greeting}, ${account.username}`;
  const avatar = avatarNode(account);
  if (avatar.tagName === "IMG") {
    $("splash-avatar").hidden = false;
    $("splash-avatar").src = avatar.src;
    $("splash-avatar").onerror = () => {
      $("splash-avatar").hidden = true;
      $("splash-fallback").hidden = false;
      $("splash-fallback").className = avatarFallback(account).className;
      $("splash-fallback").textContent = avatarFallback(account).textContent;
    };
    $("splash-fallback").hidden = true;
  } else {
    $("splash-avatar").hidden = true;
    $("splash-fallback").hidden = false;
    $("splash-fallback").className = avatar.className;
    $("splash-fallback").textContent = avatar.textContent;
  }
  $("splash").hidden = false;
  setAppNav(false);
  clearTimeout(splashTimer);
  splashTimer = setTimeout(finishSplash, 1800);
}

async function finishSplash() {
  clearTimeout(splashTimer);
  if ($("splash").hidden) return;
  $("splash").hidden = true;
  try {
    await api("/api/me/welcomed", { method: "POST" });
  } catch {
    // The splash still continues if the flag cannot be saved.
  }
  await enterApp();
}

function showLanding() {
  hideAppViews();
  $("setup-landing").hidden = false;
  $("refresh").hidden = true;
  $("switch-user").hidden = true;
  $("settings-open").hidden = true;
  $("user-menu").hidden = true;
  setAppNav(false);
}

function showWizard(step = 1) {
  hideAppViews();
  $("wizard").hidden = false;
  $("refresh").hidden = true;
  $("switch-user").hidden = true;
  $("settings-open").hidden = true;
  $("user-menu").hidden = true;
  setAppNav(false);
  wizardStep = step;
  sessionStorage.setItem("media_svc_setup_started", "1");
  sessionStorage.setItem("media_svc_setup_step", String(step));
  if (location.search) history.replaceState(null, "", "/");
  renderWizard();
}

function renderWizard() {
  sessionStorage.setItem("media_svc_setup_step", String(wizardStep));
  $("wizard-step-label").textContent = `Step ${wizardStep} of 5`;
  $("wizard-network").hidden = wizardStep !== 1;
  $("wizard-anilist").hidden = wizardStep !== 2;
  $("wizard-security").hidden = wizardStep !== 3;
  $("wizard-finish").hidden = wizardStep !== 4;
  $("wizard-done").hidden = wizardStep !== 5;
  const titles = ["Identity and network", "AniList app and account", "PIN and authenticator", "Defaults and finish", "Open on your network"];
  $("wizard-title").textContent = titles[wizardStep - 1];
  if (!setup) return;
  if (wizardStep === 1) {
    $("setup-name").value = setup.instance_name;
    $("setup-port").value = setup.port;
    $("setup-lan").checked = setup.allow_lan;
    $("setup-lan").disabled = setup.bind_locked;
    $("setup-port").disabled = setup.bind_locked;
    updateSetupUrls();
  }
  if (wizardStep === 2) {
    const linked = !!me?.anilist_linked || !!me?.anilist;
    $("setup-client-id").value = setup.client_id || "";
    $("setup-client-secret").value = "";
    $("setup-secret-hint").hidden = !setup.client_secret_set;
    $("setup-redirect-2").textContent = setup.redirect_uri;
    $("wizard-anilist-name").hidden = !linked;
    $("wizard-anilist-name").textContent = linked ? `Connected as ${me.username}.` : "";
    $("setup-link-anilist").hidden = linked;
    $("setup-anilist-continue").hidden = !linked;
    $("wizard-anilist-error").textContent = wizardAuthError;
    wizardAuthError = "";
  }
  if (wizardStep === 3) renderSetupSecurity();
  if (wizardStep === 5) renderSetupDone();
  syncRememberMe();
}

function renderSetupDone() {
  const lan = !!setup?.allow_lan;
  const port = Number(setup?.port) || 8080;
  const host = lan ? (setup?.mdns_host || "") : "";
  const shortHost = host.replace(/\.local$/i, "");
  const urls = setup?.lan_urls || [];
  $("setup-done-lan-url").textContent = lan
    ? (host ? `http://${host}:${port}` : "DNS name unavailable")
    : "Turn on network access to share a DNS name";
  $("setup-done-lan-ip").textContent = lan ? (urls[1] || "IP address unavailable") : `http://127.0.0.1:${port}`;
  showLanFallback("setup-done-lan-fallback", lan, shortHost, port);
  $("setup-copy-done-lan").hidden = !lan || !host;
  $("setup-copy-done-lan-ip").hidden = !lan || !urls[1];
}

function syncRememberMe() {
  const setupPin = $("setup-password")?.value.trim() || "";
  if ($("setup-remember-label")) $("setup-remember-label").hidden = !setupPin;
  const addPin = $("add-password")?.value.trim() || "";
  if ($("add-remember-label")) $("add-remember-label").hidden = !addPin;
}

function renderSetupSecurity() {
  const linked = !!me?.anilist_linked || !!me?.anilist;
  $("wizard-security-name").textContent = linked ? `Connected as ${me.username}.` : "Connect AniList before choosing a PIN.";
  $("wizard-user-fields").hidden = !!me?.pin_set;
  $("setup-totp-offer").hidden = !!me?.totp_bound || !$("setup-totp-enroll").hidden;
  $("setup-totp-status").textContent = me?.totp_bound ? "Authenticator is bound." : "No authenticator is bound yet.";
  if (me?.totp_bound) $("setup-totp-enroll").hidden = true;
  $("wizard-security-error").textContent = "";
}

function updateSetupUrls() {
  const port = Number($("setup-port").value) || 8080;
  const lan = $("setup-lan").checked;
  const here = location.hostname;
  const onThisDevice = here && here !== "127.0.0.1" && here !== "localhost";
  $("setup-local-label").textContent = onThisDevice ? "This device" : "This computer";
  $("setup-local-url").textContent = onThisDevice ? `http://${here}:${port}` : `http://127.0.0.1:${port}`;
  $("setup-local-note").textContent = onThisDevice
    ? "Use this address on this phone, TV, or computer."
    : "Use this address on the machine running Media-Svc.";
  const slug = instanceSlug($("setup-name").value);
  const lanUrls = (setup?.lan_urls || []).map((url) => url.replace(/:\d+$/, `:${port}`));
  $("setup-lan-url").textContent = lan ? `http://${slug}.local:${port}` : "Turn on network access to share a LAN name";
  $("setup-lan-ip").textContent = lan ? (lanUrls[1] || "LAN address unavailable") : "Turn on network access to share a LAN address";
  showLanFallback("setup-lan-fallback", lan, slug, port);
  $("setup-copy-lan").hidden = !lan;
  $("setup-copy-lan-ip").hidden = !lan || !lanUrls[1];
  $("setup-lan-ip-row").hidden = lan && $("setup-lan-ip").textContent === $("setup-local-url").textContent;
  const restartNeeded = !!(setup && (setup.restart_required || port !== setup.listen_port || lan !== (setup.listen_host === "0.0.0.0")));
  $("setup-restart").hidden = !restartNeeded;
  $("setup-restart-now").hidden = !(setup && setup.restart_required);
  applyInstance($("setup-name").value.trim() || "Media-Svc");
}

function copyAddress(button, value) {
  const showCopied = () => {
    window.clearTimeout(button.copyTimer);
    button.classList.add("copied");
    button.textContent = "✓ Copied";
    button.copyTimer = window.setTimeout(() => {
      button.classList.remove("copied");
      button.textContent = "Copy";
    }, 1500);
  };
  if (copyWithFallback(value)) {
    showCopied();
    return;
  }
  if (navigator.clipboard?.writeText) {
    navigator.clipboard.writeText(value).then(
      showCopied,
      () => notice("Copy failed. Select the text and copy it yourself.", true),
    );
    return;
  }
  notice("Copy failed. Select the text and copy it yourself.", true);
}

function copyWithFallback(value) {
  const field = document.createElement("textarea");
  field.value = value;
  field.setAttribute("readonly", "");
  field.style.position = "fixed";
  field.style.top = "0";
  field.style.left = "0";
  field.style.opacity = "0";
  document.body.appendChild(field);
  field.focus();
  field.select();
  field.setSelectionRange(0, value.length);
  let copied = false;
  try {
    copied = document.execCommand("copy");
  } catch {
    copied = false;
  }
  field.remove();
  return copied;
}

async function openSettings() {
  leavePlayback();
  seriesPage = null;
  leaveSeriesUrl();
  hideAppViews();
  $("settings-view").hidden = false;
  setAppNav(Boolean(me));
  $("settings-hide-adult").checked = !!me?.hide_adult;
  $("settings-audio").value = me?.audio_lang || "sub";
  $("settings-tunnel").checked = !!me?.tunnel_playback;
  $("settings-playback-countdown").checked = playbackCountdownOn();
  $("settings-next-countdown").checked = nextEpisodeCountdownOn();
  $("settings-countdown").value = String(countdownSeconds());
  $("settings-countdown").disabled = !countdownSecondsEnabled();
  $("settings-skip-update-nag").checked = !!me?.skip_update_nag;
  const linked = me?.anilist && !me.anilist.expired;
  $("settings-anilist").textContent = linked
    ? `Linked to AniList as ${me.anilist.username}.`
    : me?.anilist_linked ? "AniList link expired. Link it again." : "AniList is not linked.";
  $("settings-link").hidden = !!linked;
  $("settings-unlink").hidden = !me?.anilist_linked;
  $("settings-current-pin").hidden = !me?.pin_set;
  $("settings-current-pin").closest("label").hidden = !me?.pin_set;
  $("settings-current-pin").value = "";
  $("settings-pin").value = "";
  $("settings-remove-pin").hidden = !me?.pin_set;
  $("settings-totp").textContent = me?.totp_bound
    ? "An authenticator is bound. If you lose your PIN, choose Forgot PIN on the sign-in screen and enter the current 6-digit code from the app."
    : "No authenticator is bound. Bind one if you set a PIN and want a way back in. If you lose that PIN, you can enter a 6-digit code from the app to set a new one.";
  $("settings-totp-bind").hidden = !!me?.totp_bound;
  $("settings-totp-unbind").hidden = !me?.totp_bound;
  $("settings-totp-code-label").hidden = !(me?.totp_bound && !me?.pin_set);
  $("settings-totp-code").value = "";
  $("settings-error").textContent = "";
  renderSettingsNetwork(users);
  loadUpdateStatus();
  loadReleaseChoices();
}

async function loadReleaseChoices() {
  const select = $("settings-release");
  const button = $("settings-install-release");
  select.replaceChildren(el("option", { value: "", textContent: "Loading recent versions…" }));
  button.disabled = true;
  button.classList.remove("primary");
  try {
    const info = await api("/api/update/releases");
    const releases = info.releases || [];
    if (!releases.length) {
      select.replaceChildren(el("option", { value: "", textContent: "No published versions found" }));
      return;
    }
    select.replaceChildren(...releases.map((release) => {
      const when = release.published_at ? new Date(release.published_at).toLocaleString() : "";
      const label = `${release.tag}${release.current ? " (running)" : ""}${when ? ` · ${when}` : ""}`;
      return el("option", { value: release.tag, textContent: label });
    }));
    const current = releases.find((release) => release.current);
    if (current) select.value = current.tag;
    syncInstallReleaseButton();
  } catch (e) {
    select.replaceChildren(el("option", { value: "", textContent: e.message }));
    button.disabled = true;
    button.classList.remove("primary");
  }
}

function syncInstallReleaseButton() {
  const select = $("settings-release");
  const button = $("settings-install-release");
  const current = [...select.options].find((option) => option.textContent.includes("(running)"));
  const other = !!select.value && select.value !== current?.value;
  button.disabled = !other;
  button.classList.toggle("primary", other);
}

async function loadUpdateStatus() {
  try {
    const info = await api("/api/update");
    renderUpdateStatus(info);
  } catch (e) {
    $("settings-update-status").textContent = e.message;
  }
}

function renderUpdateStatus(info) {
  $("settings-update-current").textContent = `Current version ${info?.version || ""}.`;
  $("settings-update-status").textContent = info?.message || "Check for a newer Media-Svc build.";
  $("settings-install-update").hidden = !info?.update_available;
  showUpdateBanner(!!info?.update_available);
}

function showUpdateBanner(visible) {
  $("update-banner").hidden = !visible || !!me?.skip_update_nag;
}

async function checkForUpdateBanner() {
  try {
    const info = await api("/api/update/check", { method: "POST" });
    showUpdateBanner(!!info?.update_available);
  } catch {
    showUpdateBanner(false);
  }
}

async function restartMediaSvc(statusId) {
  const status = statusId ? $(statusId) : null;
  if (status) status.textContent = "Media-Svc is restarting.";
  const nextPort = Number(setup?.port || users?.port) || 8080;
  const allowLan = setup ? !!setup.allow_lan : !!users?.allow_lan;
  const path = users?.onboarding_complete ? "/api/restart" : "/api/setup/restart";
  try {
    const result = await api(path, { method: "POST" });
    if (status) status.textContent = result.message || "Media-Svc is restarting.";
    const host = location.hostname;
    const loopback = host === "127.0.0.1" || host === "localhost";
    const targetHost = !allowLan && !loopback ? "127.0.0.1" : host;
    const targetPort = Number(result.port) || nextPort;
    const sameAddress = targetHost === host && targetPort === Number(location.port || 80);
    for (let attempt = 0; attempt < 30; attempt += 1) {
      await new Promise((resolve) => setTimeout(resolve, 1000));
      if (!sameAddress) {
        if (attempt >= 2) {
          location.href = `http://${targetHost}:${targetPort}/`;
          return;
        }
        continue;
      }
      try {
        const response = await fetch("/healthz");
        if (response.ok) {
          location.reload();
          return;
        }
      } catch {
        // The restart drops the connection until Media-Svc is listening again.
      }
    }
    if (status) status.textContent = "Media-Svc did not come back. Start it again.";
  } catch (e) {
    if (status) status.textContent = e.message;
  }
}

async function installUpdate(statusId, tag) {
  const status = statusId ? $(statusId) : null;
  if (status) status.textContent = tag ? "Installing the selected version…" : "Downloading the update…";
  $("update-now").disabled = true;
  $("settings-install-update").disabled = true;
  $("settings-install-release").disabled = true;
  try {
    const result = await api("/api/update/install", {
      method: "POST",
      headers: tag ? { "Content-Type": "application/json" } : undefined,
      body: tag ? JSON.stringify({ tag }) : undefined,
    });
    if (status) status.textContent = result.message || "Media-Svc is restarting.";
    $("update-banner").querySelector("p").textContent = result.message || "Media-Svc is restarting.";
    for (let attempt = 0; attempt < 30; attempt += 1) {
      await new Promise((resolve) => setTimeout(resolve, 1000));
      try {
        const response = await fetch("/healthz");
        if (response.ok) {
          location.reload();
          return;
        }
      } catch {
        // The restart drops the connection until the new build is listening.
      }
    }
    notice("Media-Svc did not come back after the update. Start it again.", true);
  } catch (e) {
    if (status) status.textContent = "";
    notice(e.message, true);
  } finally {
    $("update-now").disabled = false;
    $("settings-install-update").disabled = false;
    syncInstallReleaseButton();
  }
}

function renderSettingsNetwork(info) {
  const lan = !!info?.allow_lan;
  const urls = info?.lan_urls || [];
  const port = Number(info?.port) || 8080;
  const host = lan ? (info?.mdns_host || "") : "";
  const shortHost = host.replace(/\.local$/i, "");
  $("settings-lan-url").textContent = lan
    ? (host ? `http://${host}:${port}` : "LAN name unavailable")
    : "Turn on network access in setup to share a LAN name";
  $("settings-lan-ip").textContent = lan ? (urls[1] || "LAN address unavailable") : "Turn on network access in setup to share a LAN address";
  showLanFallback("settings-lan-fallback", lan, shortHost, port);
  $("settings-redirect").textContent = info?.redirect_uri || "";
  $("settings-copy-lan").hidden = !lan || !host;
  $("settings-copy-lan-ip").hidden = !lan || !urls[1];
  $("settings-restart-note").hidden = !info?.restart_required;
}

function instanceSlug(name) {
  let out = "";
  let dash = false;
  for (const ch of name) {
    if (/[A-Za-z0-9]/.test(ch)) {
      out += ch.toLowerCase();
      dash = false;
    } else if (out && !dash) {
      out += "-";
      dash = true;
    }
    if (out.length >= 63) break;
  }
  const trimmed = out.replace(/^-+|-+$/g, "");
  return trimmed || "media-svc";
}

function showLanFallback(id, lan, shortHost, port) {
  const fallback = $(id);
  const host = lan && shortHost ? String(shortHost).replace(/^https?:\/\//, "").replace(/\.local$/i, "").replace(/:\d+$/, "") : "";
  if (!host || host.includes(".") || host.includes(":")) {
    fallback.hidden = true;
    fallback.textContent = "";
    return;
  }
  const usedPort = Number(port) || 8080;
  fallback.hidden = false;
  fallback.textContent = `If your router resolves the bare hostname, http://${host}:${usedPort} also works.`;
}

$("setup-start").addEventListener("click", () => {
  sessionStorage.setItem("media_svc_setup_started", "1");
  showWizard(1);
});
$("setup-name").addEventListener("input", updateSetupUrls);
$("setup-port").addEventListener("input", async () => {
  updateSetupUrls();
  const port = Number($("setup-port").value);
  if (!Number.isInteger(port) || port < 1024 || port > 65535) {
    $("setup-port-status").textContent = "Port must be between 1024 and 65535.";
    return;
  }
  try {
    const check = await api(`/api/setup/port?port=${port}&allow_lan=${$("setup-lan").checked ? "1" : "0"}`);
    $("setup-port-status").textContent = check.available ? "Port is available." : "That port is already in use.";
  } catch (e) {
    $("setup-port-status").textContent = e.message;
  }
});
$("setup-lan").addEventListener("change", updateSetupUrls);
$("recover-anilist-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  $("recover-anilist-error").textContent = "";
  try {
    const saved = await api("/api/recover/anilist", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        client_id: $("recover-client-id").value,
        client_secret: $("recover-client-secret").value,
      }),
    });
    users.client_id = saved.client_id;
    users.client_secret_set = saved.client_secret_set;
    users.redirect_uri = saved.redirect_uri;
    renderAnilistRecovery();
    notice("AniList app saved. Choose the profile to reconnect.");
  } catch (e) {
    $("recover-anilist-error").textContent = e.message;
  }
});
document.addEventListener("click", (event) => {
  const button = event.target.closest(".copy-field button");
  if (!button || button.hidden) return;
  const code = button.parentElement?.querySelector("code");
  if (!code?.textContent) return;
  copyAddress(button, code.textContent);
});

$("wizard-network").addEventListener("submit", async (event) => {
  event.preventDefault();
  $("wizard-network-error").textContent = "";
  try {
    setup = await api("/api/setup/network", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        instance_name: $("setup-name").value,
        port: Number($("setup-port").value),
        allow_lan: $("setup-lan").checked,
      }),
    });
    applyInstance(setup.instance_name);
    if (setup.restart_required) {
      renderWizard();
      $("setup-restart").hidden = false;
      $("setup-restart-now").hidden = false;
      $("wizard-network-error").textContent = "Restart Media-Svc before connecting AniList, so the return address matches the running server.";
      return;
    }
    wizardStep = 2;
    renderWizard();
  } catch (e) {
    $("wizard-network-error").textContent = e.message;
  }
});

$("wizard-anilist-back").addEventListener("click", () => { wizardStep = 1; renderWizard(); });
$("wizard-anilist").addEventListener("submit", async (event) => {
  event.preventDefault();
  $("wizard-anilist-error").textContent = "";
  try {
    setup = await api("/api/setup/anilist", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        client_id: $("setup-client-id").value,
        client_secret: $("setup-client-secret").value,
      }),
    });
    location.href = "/auth/anilist/start";
  } catch (e) {
    $("wizard-anilist-error").textContent = e.message;
  }
});

$("setup-anilist-continue").addEventListener("click", () => {
  showWizard(3);
});
$("wizard-security-back").addEventListener("click", () => { wizardStep = 2; renderWizard(); });
$("wizard-security").addEventListener("submit", async (event) => {
  event.preventDefault();
  $("wizard-security-error").textContent = "";
  if (!$("setup-totp-enroll").hidden) {
    $("wizard-security-error").textContent = "Confirm or cancel the authenticator before continuing.";
    return;
  }
  try {
    if (!me?.pin_set) {
      const saved = await api("/api/pin", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          pin: $("setup-password").value,
          remember: $("setup-remember").checked,
        }),
      });
      me = saved.account;
    }
    setup = await api("/api/setup");
    showWizard(4);
  } catch (e) {
    $("wizard-security-error").textContent = e.message;
  }
});
$("setup-totp-begin").addEventListener("click", async () => {
  $("wizard-security-error").textContent = "";
  try {
    if (!me?.pin_set && $("setup-password").value) {
      const saved = await api("/api/pin", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          pin: $("setup-password").value,
          remember: $("setup-remember").checked,
        }),
      });
      me = saved.account;
    }
    const started = await api("/api/totp/start", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: "{}",
    });
    $("setup-totp-secret").textContent = started.secret;
    $("setup-totp-otpauth").href = started.otpauth_url;
    renderTotpQr(started.otpauth_url, $("setup-totp-qr"));
    $("setup-totp-offer").hidden = true;
    $("setup-totp-enroll").hidden = false;
    $("setup-totp-pin-label").hidden = !me?.pin_set;
    $("setup-totp-pin").value = "";
    $("setup-totp-code").value = "";
    $("wizard-user-fields").hidden = true;
  } catch (e) {
    $("wizard-security-error").textContent = e.message;
  }
});
$("setup-totp-cancel").addEventListener("click", async () => {
  await cancelTotpPending();
  $("setup-totp-enroll").hidden = true;
  renderSetupSecurity();
});
$("setup-totp-confirm").addEventListener("click", async () => {
  $("wizard-security-error").textContent = "";
  if (me?.pin_set && !$("setup-totp-pin").value) {
    $("wizard-security-error").textContent = "Enter the current PIN to bind an authenticator.";
    return;
  }
  try {
    const saved = await api("/api/totp/confirm", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        code: $("setup-totp-code").value,
        current_pin: $("setup-totp-pin").value,
      }),
    });
    me = saved.account;
    $("setup-totp-enroll").hidden = true;
    renderSetupSecurity();
  } catch (e) {
    $("wizard-security-error").textContent = e.message;
  }
});
$("wizard-finish-back").addEventListener("click", () => { wizardStep = 3; renderWizard(); });
$("wizard-finish").addEventListener("submit", async (event) => {
  event.preventDefault();
  $("wizard-finish-error").textContent = "";
  try {
    await api("/api/setup/defaults", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        audio_lang: $("setup-audio").value,
        sync_threshold: Number($("setup-threshold").value) / 100,
      }),
    });
    const finished = await api("/api/setup/finish", { method: "POST" });
    me = finished.account;
    users = await api("/api/users");
    setup = users;
    sessionStorage.setItem("media_svc_setup_addresses", "1");
    sessionStorage.removeItem("media_svc_setup_started");
    history.replaceState(null, "", "/");
    showWizard(5);
  } catch (e) {
    $("wizard-finish-error").textContent = e.message;
  }
});

function syncFactoryResetButton() {
  const ready = $("factory-reset-confirm").value.includes("RESET");
  $("factory-reset-submit").classList.toggle("danger", !ready);
  $("factory-reset-submit").classList.toggle("danger-ready", ready);
}
$("factory-reset-confirm").addEventListener("input", syncFactoryResetButton);
$("factory-reset-open").addEventListener("click", () => showFactoryReset(true));
$("factory-reset-cancel").addEventListener("click", () => {
  showFactoryReset(false);
  renderUsers();
});
$("factory-reset-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  $("factory-reset-error").textContent = "";
  try {
    await api("/api/factory-reset", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ confirm: $("factory-reset-confirm").value }),
    });
    sessionStorage.removeItem("media_svc_setup_started");
    sessionStorage.removeItem("media_svc_setup_step");
    location.replace("/");
  } catch (e) {
    $("factory-reset-error").textContent = e.message;
  }
});
$("login-back").addEventListener("click", () => {
  loginUser = null;
  renderUsers();
  $("add-account").hidden = false;
});
$("login-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  $("login-error").textContent = "";
  try {
    const session = await api("/api/login", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        user_id: loginUser.id,
        pin: $("login-password").value,
        remember: $("remember-user").checked,
      }),
    });
    users = await api("/api/users");
    if (!users.onboarding_complete) {
      setup = await api("/api/setup");
      me = session.account;
      showWizard(3);
      return;
    }
    showSplash(session.account);
  } catch (e) {
    $("login-error").textContent = e.message;
  }
});
$("add-user-cancel").addEventListener("click", async () => {
  try {
    await api("/api/session", { method: "DELETE" });
  } catch {
    // The picker still returns if the pending session is already gone.
  }
  users = await api("/api/users");
  showUserSelect();
});
async function saveOptionalPin(pin, remember) {
  return api("/api/pin", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ pin, remember }),
  });
}
$("add-skip-pin").addEventListener("click", async () => {
  $("add-user-error").textContent = "";
  try {
    const session = await saveOptionalPin("", $("add-remember").checked);
    users = await api("/api/users");
    if (!users.onboarding_complete) {
      setup = await api("/api/setup");
      me = session.account;
      showWizard(3);
      return;
    }
    await afterAccountReady(session.account, () => showSplash(session.account));
  } catch (e) {
    $("add-user-error").textContent = e.message;
  }
});
$("add-user-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  $("add-user-error").textContent = "";
  try {
    const session = await saveOptionalPin($("add-password").value, $("add-remember").checked);
    users = await api("/api/users");
    if (!users.onboarding_complete) {
      setup = await api("/api/setup");
      me = session.account;
      showWizard(3);
      return;
    }
    await afterAccountReady(session.account, () => showSplash(session.account));
  } catch (e) {
    $("add-user-error").textContent = e.message;
  }
});

$("login-recover").addEventListener("click", () => {
  $("login-form").hidden = true;
  $("recover-form").hidden = false;
  $("recover-name").textContent = loginUser?.username || "";
  $("recover-code").value = "";
  $("recover-pin").value = "";
  $("recover-error").textContent = "";
  $("recover-code").focus();
});
$("recover-back").addEventListener("click", () => {
  $("recover-form").hidden = true;
  $("login-form").hidden = false;
  $("login-password").focus();
});
$("recover-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  $("recover-error").textContent = "";
  try {
    const session = await api("/api/pin/recover", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        user_id: loginUser.id,
        code: $("recover-code").value,
        pin: $("recover-pin").value,
        remember: $("recover-remember").checked,
      }),
    });
    users = await api("/api/users");
    showSplash(session.account);
  } catch (e) {
    $("recover-error").textContent = e.message;
  }
});
async function cancelTotpPending() {
  try {
    await api("/api/totp/cancel", { method: "POST" });
  } catch {
    /* leaving the offer is enough even if the pending secret is already gone */
  }
}
$("totp-skip").addEventListener("click", async () => {
  await cancelTotpPending();
  finishTotp();
});
$("totp-cancel").addEventListener("click", async () => {
  await cancelTotpPending();
  if (totpFromSettings) finishTotp();
  else {
    $("totp-enroll").hidden = true;
    $("totp-offer").hidden = false;
  }
});
$("totp-begin").addEventListener("click", async () => {
  $("totp-offer-error").textContent = "";
  try {
    await startTotpEnroll($("totp-current-pin").value);
  } catch (e) {
    $("totp-offer-error").textContent = e.message;
  }
});
$("totp-confirm").addEventListener("click", async () => {
  $("totp-error").textContent = "";
  if (me?.pin_set && !$("totp-enroll-pin").value) {
    $("totp-error").textContent = "Enter the current PIN to bind an authenticator.";
    return;
  }
  try {
    const saved = await api("/api/totp/confirm", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        code: $("totp-code").value,
        current_pin: $("totp-enroll-pin").value,
      }),
    });
    me = saved.account;
    finishTotp();
  } catch (e) {
    $("totp-error").textContent = e.message;
  }
});
$("settings-totp-bind").addEventListener("click", async () => {
  $("settings-error").textContent = "";
  totpNext = () => openSettings();
  totpFromSettings = true;
  hideAppViews();
  setAppNav(false);
  $("totp-setup").hidden = false;
  $("totp-setup-title").textContent = "Bind authenticator";
  try {
    await startTotpEnroll();
  } catch (e) {
    finishTotp();
    $("settings-error").textContent = e.message;
  }
});
$("settings-totp-unbind").addEventListener("click", async () => {
  $("settings-error").textContent = "";
  try {
    const saved = await api("/api/totp/unbind", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        current_pin: $("settings-current-pin").value,
        code: $("settings-totp-code").value,
      }),
    });
    me = saved.account;
    openSettings();
    notice("Authenticator unbound.");
  } catch (e) {
    $("settings-error").textContent = e.message;
  }
});
$("splash").addEventListener("click", finishSplash);
$("settings-open").addEventListener("click", () => { closeUserPop(); openSettings(); });
$("user-menu").addEventListener("click", (event) => {
  event.stopPropagation();
  const open = $("user-pop").hidden;
  $("user-pop").hidden = !open;
  $("user-menu").setAttribute("aria-expanded", String(open));
});
$("nav-library").addEventListener("click", () => {
  leavePlayback();
  if (seriesPage || !$("series-view").hidden) closeSeries();
  view = "library";
  if ($("settings-view").hidden && $("library-view").hidden) enterApp();
  else {
    $("settings-view").hidden = true;
    $("airing-view").hidden = true;
    $("library-view").hidden = false;
    render();
  }
});
$("nav-discover").addEventListener("click", () => {
  leavePlayback();
  closeListDialog();
  seriesPage = null;
  leaveSeriesUrl();
  document.body.classList.remove("series-open");
  $("series-view").hidden = true;
  $("settings-view").hidden = true;
  $("player").hidden = true;
  $("airing-view").hidden = true;
  $("library-view").hidden = false;
  view = "discover";
  render();
  loadDiscoverFilters();
  loadDiscover();
});
$("nav-airing").addEventListener("click", () => {
  leavePlayback();
  closeListDialog();
  seriesPage = null;
  leaveSeriesUrl();
  document.body.classList.remove("series-open");
  $("series-view").hidden = true;
  $("settings-view").hidden = true;
  $("player").hidden = true;
  $("library-view").hidden = true;
  $("airing-view").hidden = false;
  view = "airing";
  setAppNav(Boolean(library.account));
  loadAiring();
});
$("airing-planning").addEventListener("change", () => loadAiring());
$("notify-bell").addEventListener("click", async (event) => {
  event.stopPropagation();
  closeUserPop();
  const open = $("notify-pop").hidden;
  if (!open) {
    closeNotifyPop();
    return;
  }
  $("notify-pop").hidden = false;
  $("notify-bell").setAttribute("aria-expanded", "true");
  await loadNotifications();
  renderNotifications();
  try {
    const saved = await api("/api/notifications/read", { method: "POST", headers: { "Content-Type": "application/json" }, body: "{}" });
    notifications = saved;
    renderNotifications();
  } catch {
    /* the dropdown still lists alerts if the local read mark fails */
  }
});
$("nav-settings").addEventListener("click", openSettings);
$("brand").addEventListener("click", () => {
  if (!me) return;
  leavePlayback();
  seriesPage = null;
  leaveSeriesUrl();
  if (!$("series-view").hidden) closeSeries();
  else if (!$("settings-view").hidden || $("library-view").hidden) enterApp();
  else {
    view = "library";
    render();
  }
});
$("refresh").addEventListener("click", closeUserPop);
$("switch-user").addEventListener("click", closeUserPop);
document.addEventListener("click", (event) => {
  if (!$("user-pop").hidden && !event.target.closest(".topbar-user")) closeUserPop();
  if (!$("notify-pop").hidden && !event.target.closest(".topbar-user")) closeNotifyPop();
});
$("settings-back").addEventListener("click", () => enterApp());
$("settings-hide-adult").addEventListener("change", async () => {
  try {
    const saved = await api("/api/me", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ hide_adult: $("settings-hide-adult").checked }),
    });
    me = saved.account;
    filtersLoaded = false;
  } catch (e) {
    $("settings-error").textContent = e.message;
  }
});
$("settings-tunnel").addEventListener("change", async () => {
  try {
    const saved = await api("/api/me", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ tunnel_playback: $("settings-tunnel").checked }),
    });
    me = saved.account;
  } catch (e) {
    $("settings-tunnel").checked = !!me?.tunnel_playback;
    $("settings-error").textContent = e.message;
  }
});
$("settings-playback-countdown").addEventListener("change", async () => {
  $("settings-error").textContent = "";
  try {
    const saved = await api("/api/me", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ playback_countdown: $("settings-playback-countdown").checked }),
    });
    me = saved.account;
    $("settings-playback-countdown").checked = playbackCountdownOn();
    $("settings-countdown").disabled = !countdownSecondsEnabled();
  } catch (e) {
    $("settings-playback-countdown").checked = playbackCountdownOn();
    $("settings-countdown").disabled = !countdownSecondsEnabled();
    $("settings-error").textContent = e.message;
  }
});
$("settings-next-countdown").addEventListener("change", async () => {
  $("settings-error").textContent = "";
  try {
    const saved = await api("/api/me", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ next_episode_countdown: $("settings-next-countdown").checked }),
    });
    me = saved.account;
    $("settings-next-countdown").checked = nextEpisodeCountdownOn();
    $("settings-countdown").disabled = !countdownSecondsEnabled();
  } catch (e) {
    $("settings-next-countdown").checked = nextEpisodeCountdownOn();
    $("settings-countdown").disabled = !countdownSecondsEnabled();
    $("settings-error").textContent = e.message;
  }
});
$("settings-countdown").addEventListener("change", async () => {
  $("settings-error").textContent = "";
  const secs = Number($("settings-countdown").value);
  if (!Number.isInteger(secs) || secs < 1 || secs > 59) {
    $("settings-countdown").value = String(countdownSeconds());
    $("settings-error").textContent = "Countdown must be between 1 and 59 seconds.";
    return;
  }
  try {
    const saved = await api("/api/me", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ countdown_secs: secs }),
    });
    me = saved.account;
    $("settings-countdown").value = String(countdownSeconds());
  } catch (e) {
    $("settings-countdown").value = String(countdownSeconds());
    $("settings-error").textContent = e.message;
  }
});
$("settings-audio").addEventListener("change", async () => {
  try {
    const saved = await api("/api/me", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ audio_lang: $("settings-audio").value }),
    });
    me = saved.account;
    setLang(me.audio_lang);
  } catch (e) {
    $("settings-error").textContent = e.message;
  }
});
async function saveSettingsPin(pin) {
  $("settings-error").textContent = "";
  try {
    const saved = await api("/api/me", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        pin,
        current_pin: $("settings-current-pin").value,
      }),
    });
    me = saved.account;
    openSettings();
    notice(me.pin_set ? "PIN saved." : "PIN removed.");
  } catch (e) {
    $("settings-error").textContent = e.message;
  }
}
$("settings-save-pin").addEventListener("click", () => {
  const pin = $("settings-pin").value;
  if (!pin) {
    $("settings-error").textContent = "Enter a new PIN, or use Remove PIN.";
    return;
  }
  saveSettingsPin(pin);
});
$("settings-remove-pin").addEventListener("click", () => saveSettingsPin(""));
$("settings-unlink").addEventListener("click", async () => {
  try {
    const saved = await api("/api/me/unlink", { method: "POST" });
    me = saved.account;
    openSettings();
  } catch (e) {
    $("settings-error").textContent = e.message;
  }
});
$("settings-check-update").addEventListener("click", async () => {
  $("settings-error").textContent = "";
  $("settings-update-status").textContent = "Checking for a newer build…";
  try {
    renderUpdateStatus(await api("/api/update/check", { method: "POST" }));
  } catch (e) {
    $("settings-update-status").textContent = "";
    $("settings-error").textContent = e.message;
  }
});
$("settings-install-update").addEventListener("click", () => installUpdate("settings-update-status"));
$("settings-release").addEventListener("change", () => {
  syncInstallReleaseButton();
});
$("settings-skip-update-nag").addEventListener("change", async () => {
  $("settings-error").textContent = "";
  try {
    const saved = await api("/api/me", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ skip_update_nag: $("settings-skip-update-nag").checked }),
    });
    me = saved.account;
    $("settings-skip-update-nag").checked = !!me?.skip_update_nag;
    if (me?.skip_update_nag) showUpdateBanner(false);
    else checkForUpdateBanner();
  } catch (e) {
    $("settings-skip-update-nag").checked = !!me?.skip_update_nag;
    $("settings-error").textContent = e.message;
  }
});
$("settings-install-release").addEventListener("click", () => {
  const tag = $("settings-release").value;
  if (tag) installUpdate("settings-update-status", tag);
});
$("setup-done-open").addEventListener("click", () => {
  sessionStorage.removeItem("media_svc_setup_addresses");
  sessionStorage.removeItem("media_svc_setup_step");
  showSplash(me);
});
$("update-now").addEventListener("click", () => installUpdate());
$("setup-restart-now").addEventListener("click", () => restartMediaSvc("wizard-network-error"));
$("settings-restart").addEventListener("click", () => restartMediaSvc("settings-error"));
$("settings-rerun").addEventListener("click", async () => {
  try {
    setup = await api("/api/setup/reopen", { method: "POST" });
    showWizard(1);
  } catch (e) {
    $("settings-error").textContent = e.message;
  }
});

$("setup-password").addEventListener("input", syncRememberMe);
$("add-password").addEventListener("input", syncRememberMe);
$("switch-user").addEventListener("click", async () => {
  try {
    await api("/api/session", { method: "DELETE" });
    sessionStorage.setItem("media_svc_pick_user", "1");
    library = { entries: [], providers: library.providers ?? [] };
    users = await api("/api/users");
    showUserSelect();
  } catch (e) {
    notice(e.message, true);
  }
});

function paramsKeepQuery(search) {
  const params = new URLSearchParams(search);
  return params.has("choose") || params.has("connected") || params.has("set_pin") || params.has("auth_error");
}

async function start() {
  const params = new URLSearchParams(location.search);
  const seriesMatch = location.pathname.match(/^\/series\/(\d+)$/);
  if (!seriesMatch && !paramsKeepQuery(location.search)) history.replaceState(null, "", "/");
  pendingSeries = seriesMatch ? Number(seriesMatch[1]) : null;
  setLang("sub");
  try {
    users = await api("/api/users");
    applyInstance(users.instance_name);
    const session = await api("/api/session");
    me = session.account;
    const error = params.get("auth_error");
    const authMessage = error ? (AUTH_ERRORS[error] ?? "Connecting to AniList failed. See the server log.") : "";
    if (error && users.onboarding_complete) notice(authMessage, true);
    if (!users.onboarding_complete) {
      if (!session.account && users.users.length === 1 && !users.users[0].pin_set) {
        const signed = await api("/api/login", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ user_id: users.users[0].id, remember: false }),
        });
        me = signed.account;
        session.account = signed.account;
      } else if (!session.account && users.users.length) {
        showUserSelect();
        return;
      }
      setup = await api("/api/setup");
      if (error) {
        wizardAuthError = authMessage;
        showWizard(2);
        return;
      }
      if (params.has("connected") || params.has("set_pin")) {
        showWizard(3);
        if (params.has("connected")) notice("AniList connected.");
        return;
      }
      const savedStep = Number(sessionStorage.getItem("media_svc_setup_step"));
      if (setup.restart_required) {
        showWizard(1);
      } else if (savedStep >= 1 && savedStep <= 4) {
        showWizard(savedStep);
      } else if (setup.anilist_configured && !(session.account?.anilist_linked || session.account?.anilist)) {
        showWizard(2);
      } else if (users.users.length || sessionStorage.getItem("media_svc_setup_started") === "1") {
        showWizard(1);
      } else {
        showLanding();
      }
      return;
    }
    if (location.search) history.replaceState(null, "", location.pathname === "/" ? "/" : location.pathname);
    if (session.account && sessionStorage.getItem("media_svc_setup_addresses") === "1") {
      setup = users;
      showWizard(5);
      return;
    }
    if (!session.account && users.users.length === 1 && !users.users[0].pin_set && users.users[0].anilist_linked !== false && sessionStorage.getItem("media_svc_pick_user") !== "1") {
      const signed = await api("/api/login", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ user_id: users.users[0].id, remember: true }),
      });
      session.account = signed.account;
      me = signed.account;
    }
    if (!session.account) {
      showUserSelect();
      const choose = Number(params.get("choose"));
      const picked = users.users.find((user) => user.id === choose);
      if (picked) promptLogin(picked);
      return;
    }
    if (params.has("connected")) {
      await enterApp();
      notice("AniList connected.");
      return;
    }
    showSplash(session.account);
  } catch (e) {
    notice(e.message, true);
  }
}

function relativeAired(createdAt) {
  const delta = Math.max(0, Math.floor(Date.now() / 1000) - createdAt);
  if (delta < 60) return "just now";
  if (delta < 3600) return `${Math.floor(delta / 60)}m ago`;
  if (delta < 86400) return `${Math.floor(delta / 3600)}h ago`;
  return `${Math.floor(delta / 86400)}d ago`;
}

function countdownLabel(airingAt) {
  const delta = airingAt - Math.floor(Date.now() / 1000);
  if (delta <= 0) {
    const ago = Math.abs(delta);
    if (ago < 3600) return `Aired ${Math.max(1, Math.floor(ago / 60))}m ago`;
    if (ago < 86400) return `Aired ${Math.floor(ago / 3600)}h ago`;
    return "Aired";
  }
  const days = Math.floor(delta / 86400);
  const hours = Math.floor((delta % 86400) / 3600);
  const mins = Math.floor((delta % 3600) / 60);
  if (days) return `${days}d ${hours}h`;
  if (hours) return `${hours}h ${mins}m`;
  return `${Math.max(1, mins)}m`;
}

function dayGroup(airingAt) {
  const now = new Date();
  const when = new Date(airingAt * 1000);
  const startToday = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  const startTomorrow = startToday + 86400000;
  const startLater = startTomorrow + 86400000;
  if (airingAt * 1000 < startToday) return "Recently aired";
  if (when.getTime() < startTomorrow) return airingAt * 1000 < Date.now() ? "Recently aired" : "Today";
  if (when.getTime() < startLater) return "Tomorrow";
  if (when.getTime() < startToday + 7 * 86400000) return "This Week";
  return "Later";
}

function coverThumb(src) {
  return src ? el("img", { src, alt: "", loading: "lazy" }) : el("span", { className: "no-cover" });
}

function libraryEntry(anilistId) {
  return library.entries.find((entry) => entry.anilist_id === anilistId) ?? null;
}

function renderNotifyBadge() {
  const unread = notifications.unread || 0;
  $("notify-count").hidden = unread <= 0;
  $("notify-count").textContent = unread > 9 ? "9+" : String(unread);
  $("notify-bell").setAttribute("aria-label", unread ? `Airing alerts, ${unread} unread` : "Airing alerts");
}

function renderNotifications() {
  const items = notifications.entries || [];
  $("notify-empty").hidden = items.length > 0;
  $("notify-list").replaceChildren(...items.map((item) => {
    const button = el("button", { type: "button", className: `notify-item${item.read ? "" : " unread"}` },
      coverThumb(item.cover_image),
      el("span", {},
        el("strong", { textContent: item.title }),
        el("span", { className: "muted", textContent: `Ep ${String(item.episode).padStart(2, "0")} aired · ${relativeAired(item.created_at)}` }),
      ),
    );
    button.addEventListener("click", async () => {
      closeNotifyPop();
      const entry = libraryEntry(item.anilist_id);
      if (entry) await play(entry, item.episode);
      else await openSeries(item.anilist_id);
    });
    return el("li", {}, button);
  }));
  renderNotifyBadge();
}

async function loadNotifications() {
  if (!me) return;
  try {
    notifications = await api("/api/notifications");
    renderNotifyBadge();
    if (!$("notify-pop").hidden) renderNotifications();
  } catch {
    notifications = { unread: 0, entries: [] };
    renderNotifyBadge();
  }
  clearTimeout(notifyTimer);
  notifyTimer = setTimeout(loadNotifications, 5 * 60 * 1000);
}

function renderAiring() {
  const groups = ["Recently aired", "Today", "Tomorrow", "This Week", "Later"];
  const buckets = Object.fromEntries(groups.map((name) => [name, []]));
  for (const entry of airingState.entries || []) buckets[dayGroup(entry.airing_at)].push(entry);
  const nodes = [];
  for (const name of groups) {
    if (!buckets[name].length) continue;
    const section = el("section", { className: "airing-group" }, el("h3", { className: "section-label", textContent: name }));
    for (const entry of buckets[name]) {
      const ready = entry.time_until_airing <= 0 && entry.episode > entry.user_progress;
      const row = el("article", { className: "airing-row" },
        coverThumb(entry.cover_image),
        el("div", {},
          el("strong", { textContent: entry.title }),
          el("p", { className: "episode", textContent: `Ep ${String(entry.episode).padStart(2, "0")}` }),
        ),
        el("span", { className: "when", textContent: countdownLabel(entry.airing_at) }),
      );
      if (ready) row.append(el("span", { className: "airing-ready", textContent: "Ready" }));
      else row.append(el("span"));
      row.addEventListener("click", async () => {
        if (ready) {
          const lib = libraryEntry(entry.anilist_id);
          if (lib) {
            await play(lib, entry.episode);
            return;
          }
        }
        await openSeries(entry.anilist_id);
      });
      section.append(row);
    }
    nodes.push(section);
  }
  $("airing-groups").replaceChildren(...nodes);
  $("airing-empty").hidden = (airingState.entries || []).length > 0;
}

async function loadAiring() {
  const seq = ++airingSeq;
  $("airing-error").textContent = "";
  $("airing-meta").textContent = "Loading schedule…";
  try {
    const planning = $("airing-planning").checked ? "true" : "false";
    const next = await api(`/api/airing?include_planning=${planning}`);
    if (seq !== airingSeq) return;
    airingState = next;
    $("airing-meta").textContent = `${airingState.entries.length} episode${airingState.entries.length === 1 ? "" : "s"} · past ${airingState.past_hours}h through next ${airingState.ahead_days} days`;
    renderAiring();
  } catch (e) {
    if (seq !== airingSeq) return;
    airingState = { entries: [] };
    renderAiring();
    $("airing-meta").textContent = "";
    $("airing-error").textContent = e.message;
  }
  clearTimeout(airingTimer);
  airingTimer = setTimeout(() => {
    if (!$("airing-view").hidden) renderAiring();
  }, 30000);
}

start();
