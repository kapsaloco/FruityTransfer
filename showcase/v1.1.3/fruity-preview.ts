import { initFruity, showFruityToast } from '../../src/styles/fruity/v1.1.3/components';
import { FRUITY_UI_LABEL } from '../../src/styles/fruity/v1.1.3/version';
document.querySelectorAll('[data-fruity-ui-version]').forEach(node => { node.textContent = FRUITY_UI_LABEL; });
const dispose = initFruity();
const controller = new AbortController();
const { signal } = controller;
const region = document.querySelector<HTMLElement>('#preview-toasts')!;
document.querySelectorAll<HTMLButtonElement>('[data-preview-toast]').forEach(button => {
  button.addEventListener('click', () => {
    showFruityToast(region, button.dataset.previewToast!);
  }, { signal });
});

for (const group of document.querySelectorAll('[data-preview-selectable-rows]')) {
  const rows = group.querySelectorAll<HTMLButtonElement>('button.fr-list-row--selectable');
  const selectedRow = group.querySelector('[data-preview-selected-row]')!;
  for (const row of rows) {
    row.addEventListener('click', () => {
      rows.forEach(candidate => candidate.setAttribute('aria-pressed', String(candidate === row)));
      selectedRow.textContent = `${row.querySelector('strong')!.textContent} selected.`;
    }, { signal });
  }
}

const hoverPreview = document.querySelector<HTMLInputElement>('#preview-green-hover')!;
const hoverDemo = document.querySelector('#green-hover-demo')!;
const updateHoverPreview = () => hoverDemo.toggleAttribute('data-preview-hover', hoverPreview.checked);
hoverPreview.addEventListener('change', updateHoverPreview, { signal });
updateHoverPreview();

const outcome = document.querySelector<HTMLSelectElement>('#preview-file-outcome')!;
const verdict = document.querySelector<HTMLElement>('#preview-file-verdict')!;
const message = document.querySelector('#preview-file-message')!;
const firstFile = document.querySelector('#preview-result-first')!;
const secondFile = document.querySelector('#preview-result-second')!;
const results = {
  match: ['2 files saved to Downloads.', 'Meadow photograph.jpg', 'Weekend itinerary.pdf'],
  invalid: ['1 file saved to Downloads.', 'Meadow photograph.jpg', 'Weekend itinerary.pdf could not be saved.'],
  mismatch: ['No files could be saved.', 'Meadow photograph.jpg could not be saved.', 'Weekend itinerary.pdf could not be saved.'],
};
outcome.addEventListener('change', () => {
  const state = outcome.value as keyof typeof results;
  const [summary, first, second] = results[state];
  verdict.dataset.state = state;
  message.textContent = summary;
  firstFile.textContent = first;
  secondFile.textContent = second;
}, { signal });

if (import.meta.hot) import.meta.hot.dispose(() => { dispose(); controller.abort(); });

