# Media-Svc Design System — Layered Cinema Dark

## Color Tokens (CSS Custom Properties)
--bg-canvas: #0b0d12;          /* App background */
--bg-surface: #13161f;         /* Cards, panels, inputs, dropdowns */
--bg-surface-hover: #1b1f2b;   /* Hover state, elevated modals */
--bg-glass: rgba(19, 22, 31, 0.72); /* Sticky headers, hero overlays */
--border-subtle: rgba(255, 255, 255, 0.07);
--border-focus: rgba(216, 96, 32, 0.55);

--text-primary: #f1f5f9;       /* Titles, main labels */
--text-secondary: #94a3b8;     /* Subtitles, romaji title, metadata */
--text-muted: #64748b;         /* Captions, watched episode numbers */
--text-on-accent: #ffffff;     /* White text on solid accent buttons/chips */

--accent: #d86020;             /* Logo orange: primary actions, active tab, unwatched highlight */
--accent-hover: #c85018;
--accent-soft: rgba(216, 96, 32, 0.16); /* Selected rows, subtle active pills */
--danger: #f87171;

## Typography
- Primary font: 'Inter', system-ui, -apple-system, sans-serif.
- Use `font-variant-numeric: tabular-nums` on episode grid numbers, scores, dates, and progress counters.
- Hierarchy:
  - Series Hero Title: `clamp(1.6rem, 3vw, 2.5rem)`, weight `800`, letter-spacing `-0.025em`.
  - Romaji Subtitle: `1rem`, weight `500`, color `--text-secondary`.
  - Section Labels (SYNOPSIS, RELATIONS, EPISODES): `0.72rem`, uppercase, letter-spacing `0.08em`, weight `600`, color `--text-muted`.

## Layout, Shape & Depth
- Avoid heavy `1px` borders around every nested container. Separate regions using stepped surface colors (`--bg-canvas` -> `--bg-surface` -> `--bg-surface-hover`) and generous whitespace.
- Border radius: `14px` for cards/modals, `10px` for buttons/inputs/episode tiles, `999px` for status pills.
- Posters: strict `aspect-ratio: 2 / 3`, `object-fit: cover`, subtle bottom gradient shadow, hover lift (`translateY(-3px)`) + crisp `--border-focus` ring.
- Sticky top bar: `--bg-glass` with `backdrop-filter: blur(16px)` and a single bottom hairline `--border-subtle`.

## Component Rules
- **Selected Filter/Tag rows:** Use `--accent-soft` background with `--accent` text (NOT solid bright orange with faint gray subtext).
- **Primary CTA buttons** (Watch, Finish, + Add): Solid `--accent` background with white `--text-on-accent` bold text.
- **Episode Grid (`01`..`N`):**
  - Watched (`ep <= progress`): `--bg-surface`, muted text (`--text-muted`).
  - Unwatched (`ep > progress`): `--bg-surface-hover`, primary text (`--text-primary`).
  - Next Episode (`ep === progress + 1`): `--accent-soft` background + `1.5px solid var(--accent)` ring.
- **Series Hero Banner:** Full-bleed background with a multi-stop vertical gradient fading smoothly into `--bg-canvas` so there is no hard horizontal seam.
- **Transitions:** `150ms cubic-bezier(0.2, 0.8, 0.2, 1)` on hover, focus, and view switches. Keep motion crisp and minimal.