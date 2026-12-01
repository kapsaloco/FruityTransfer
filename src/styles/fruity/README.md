# FruityUI 1.1.3

FruityUI provides the shared window shell, glass controls, and interactions for
the Fruity Suite. Fruity Transfer is the source for 1.1.3. See the [changelog](CHANGELOG.md)
for release history. The source repository also carries the interactive demos
under `showcase/`.

## Using 1.1.3 in another app

Copy the complete `src/styles/fruity/` directory into the same location in the
new app. Keep the license, changelog, and version folders together. The 1.1.3
stylesheet imports 1.1.2, which in turn imports the earlier styles.

Load `src/styles/fruity/v1.1.3/index.css` once. For a Vite desktop app, link
`/src/styles/fruity/v1.1.3/index.css` from the document head for a styled first
paint. Put host layout rules in the `app` cascade layer.

From a TypeScript entry point at `src/main.ts`:

```ts
import { initFruity } from './styles/fruity/v1.1.3/components';
import { FRUITY_UI_VERSION } from './styles/fruity/v1.1.3/version';

const disposeFruity = initFruity();
document.querySelector('[data-fruity-ui-version]')?.replaceChildren(FRUITY_UI_VERSION);

if (import.meta.hot) import.meta.hot.dispose(disposeFruity);
```

Use the version constant in About. Call the initializer after the markup is
available, once per mounted root, and dispose it before remounting. Apps using
the 1.0 initializer can switch imports to pick up the sliding highlight.

## New in 1.1.3

### PIN and password visibility

Use the shared initializer to bind the toggle. Give the input an accessible
label and an ID, and point the button’s `aria-controls` at that ID. The input
starts masked, and the toggle re-masks it when its containing dialog closes or
the initializer is disposed.

```html
<div class="fr-field">
  <label class="fr-label" for="incoming-pin">Incoming PIN</label>
  <div class="fr-password-field" data-fr-password>
    <input class="fr-input" id="incoming-pin" type="password">
    <button class="fr-button fr-button--compact fr-button--glass" type="button"
      aria-controls="incoming-pin" data-fr-password-toggle
      data-fr-show-label="Show PIN" data-fr-hide-label="Hide PIN">
      <span data-fr-password-label>Show PIN</span>
    </button>
  </div>
</div>
```

The default action labels are **Show password** and **Hide password**. Use
`data-fr-password-label` on a text span when the button also contains an icon.
For an eye icon with a slash, mark the slash with
`data-fr-password-when-visible`. The app supplies validation, storage, and
autocomplete settings.

### Selectable glass rows

Use a native button with `fr-list-row fr-list-row--selectable`, put the label
and supporting text in `fr-list-row__content`, and set `aria-pressed` to
`true` or `false`. The app manages selection and updates that attribute
when the row is activated. Native buttons support Enter and Space. The hover
lift respects reduced motion and the selected state has a forced-colors style.

Add `fr-list-row--aero` alongside `fr-list-row--selectable` for clearer glass,
a lime hover glow, and a green selected edge. The browser falls back to the
standard row styling when higher contrast or reduced transparency is requested.
Use `fr-list-row--green-hover` alongside `fr-list-row--selectable` to apply
the lime hover to the standard glass finish.

```html
<button class="fr-list-row fr-list-row--selectable fr-list-row--aero"
  type="button" aria-pressed="false">
  <span class="fr-list-row__content">
    <strong>Meadow Desktop</strong>
    <span class="fr-help">192.168.1.24</span>
  </span>
</button>
```

### File lists inside verdicts

Place a `ul.fr-verdict__files` inside `fr-verdict__content`, after
`fr-verdict__message` and any `fr-verdict__detail`. Each list item can contain
a decorative icon with `alt=""` and a filename wrapped in `bdi`. Use the
existing `match`, `invalid`, and `mismatch` verdict states for success, partial
completion, and failure. Give the list a useful accessible name when its purpose
isn't clear from the result.

```html
<div class="fr-verdict" data-state="match" role="status">
  <div class="fr-verdict__content">
    <p class="fr-verdict__message">1 file saved to Downloads.</p>
    <ul class="fr-verdict__files" aria-label="Saved files">
      <li><bdi>Meadow photograph.jpg</bdi></li>
    </ul>
  </div>
</div>
```

See the [interactive showcase](../../../showcase/v1.1.3/fruity.html) and its
[offline build instructions](../../../showcase/README.md).

## Earlier components

| Reusable addition | Integration |
| --- | --- |
| Glass pill tabs | Add `fr-tabs__list--glass-pill` to `fr-tabs__list` for the translucent pill design. Use `fr-tabs__list` on its own for the classic design. Both use the same tab markup and initializer. Set width and alignment in the host app’s layout. |
| Green glass separator | Add `fr-segments--green-glass` to `fr-segments`. Use exactly two `fr-segment` labels, each with a native radio input followed by a text span. Give the radios the same group name and check the default option. Keyboard selection works through the native radios. The highlight switches instantly with reduced motion and uses the native FruityUI selected style in forced colors. |
| Sliding tabs | Use `[data-fr-tabs]`, `.fr-tabs__list[role="tablist"]`, and `.fr-tab[role="tab"]` with the existing tab and panel ARIA links. The v1.1 initializer measures the selected tab and tracks layout changes. Reduced motion switches instantly. Wrapped rows and forced colors retain the selected button style. |
| Scrolling dialogs | Add `fr-dialog--scroll-body` to `fr-dialog`. Keep the header, body, and actions as direct children. Add `fr-glass-scrollbar` to the body for the glass track. Give a scrollable body keyboard focus and an accessible name when it needs to be scrolled without focusing a control. |
| Glass dropdown | Keep a labeled native select with an ID. Pair it with `-control`, `-trigger`, `-menu`, and `-value` IDs as shown in the example. Call `enhanceSelect(select)` from `v1.1/select.ts`. The select emits a change event on selection. Call the returned sync function after setting the value programmatically. Allow space for the overlay and place its open panel above adjacent glass panels. |
| Color picker controls | Use `fr-sv-picker` with its marker and a native input with `fr-hue-slider`. The helpers in `v1.1/color-controls.ts` provide painting, pointer capture, and arrow-key handling. The host supplies color state, accessible value text, and any history. Saturation and value are fractions between zero and one. |
| Swatches and chips | Use `fr-color-swatch` for a large sample or `fr-color-chip` for a small sample. Choose `--preview` or `--compact` for the display variants and set `--fr-swatch-color`. Pair the color with a readable label. |
| Contrast sample | Use `fr-contrast-sample` to show large and normal text in the host's chosen foreground and background colors. The host computes any contrast result. |
| Glass scrollbar | Add `fr-glass-scrollbar` to an element with a constrained height. |
| Glass disclosure header | Add `fr-disclosure--glass` to the existing `fr-disclosure` details element. |
| Inline feedback | Use `fr-field-error` for an input error, `fr-status-strip` for live status, and `fr-action-notice` with `fr-action-notice__body` for a message paired with a control. |
| Field divider | Add `fr-field-divider` to a field group or action row to separate it with a subtle glass rule. |
| Destructive actions | Add `fr-button--danger` for a destructive primary action or `fr-button--danger-hover` for a neutral action that turns red on hover. Use the existing dialog component for confirmation. |

The original buttons, panels, tabs, inputs, dialogs, disclosures, titlebar,
file chooser, and footer remain part of 1.0. FruityPalette composes them with the
new primitives. Its recent and saved palette lists, contrast checker, image
sampler, wallpaper, and desktop commands stay in the app.
