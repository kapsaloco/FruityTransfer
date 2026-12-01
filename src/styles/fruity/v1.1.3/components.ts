import { initFruity as initFoundation } from '../v1.1.2/components';

export * from '../v1.1.2/components';

export function initFruity(root: Document | HTMLElement = document): () => void {
  const disposeFoundation = initFoundation(root);
  const controller = new AbortController();
  const { signal } = controller;
  const remaskFields: (() => void)[] = [];

  const fields = Array.from(root.querySelectorAll<HTMLElement>('[data-fr-password]'));
  if (root instanceof HTMLElement && root.matches('[data-fr-password]')) fields.unshift(root);
  for (const field of fields) {
    const input = field.querySelector<HTMLInputElement>('input[type="password"]');
    const button = field.querySelector<HTMLButtonElement>('[data-fr-password-toggle]');
    if (!input || !button) continue;

    const label = button.querySelector('[data-fr-password-label]') ?? button;
    const { frShowLabel = 'Show password', frHideLabel = 'Hide password' } = button.dataset;
    const show = (visible: boolean) => {
      input.type = visible ? 'text' : 'password';
      field.toggleAttribute('data-fr-password-visible', visible);
      label.textContent = visible ? frHideLabel : frShowLabel;
    };
    const remask = () => show(false);

    remask();
    button.addEventListener('click', () => {
      if (!input.disabled) show(input.type === 'password');
    }, { signal });
    field.closest('dialog')?.addEventListener('close', remask, { signal });
    remaskFields.push(remask);
  }

  return () => {
    controller.abort();
    remaskFields.forEach(remask => remask());
    disposeFoundation();
  };
}
