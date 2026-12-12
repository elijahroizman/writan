import { request } from "./device";

// Use the same command buttons as the editor. Only the active toolbar is observed.
// Buttons stay mounted for editor subscriptions but the visible controls are native.
export function publishTools(
  id: string,
  kind: string,
  keyboard: boolean,
  update: () => void,
) {
  const view = document.querySelector<HTMLElement>(".view[data-active=true]");
  if (!view) return;
  let previous = "";
  const watched = new Set<Element>();
  const observer = new MutationObserver(sync);
  function sync() {
    const bar = view!.querySelector(".canvas-bar");
    const sheets = view!.querySelector(".m-sheets");
    for (const group of [bar, sheets]) {
      if (!group || watched.has(group)) continue;
      watched.add(group);
      observer.observe(group, {
        childList: true,
        subtree: true,
        attributes: true,
        attributeFilter: [
          "aria-pressed",
          "disabled",
          "aria-current",
          "aria-label",
        ],
      });
    }
    const describe = (group: Element | null, prefix: string) =>
      Array.from(group?.querySelectorAll("button") ?? []).flatMap(
        (button, index) => {
          if (
            kind === "md" &&
            !!button.closest(".m-quick") !==
              (keyboard && !!bar?.querySelector(".m-quick"))
          )
            return [];
          const label =
            button.getAttribute("aria-label") || button.textContent || "";
          const key = prefix + index + ":" + label;
          button.dataset.iosTool = key;
          return [
            {
              id: key,
              label,
              selected:
                button.getAttribute("aria-pressed") === "true" ||
                button.getAttribute("aria-current") === "true",
              disabled: button.disabled,
            },
          ];
        },
      );
    const tools = view!.querySelector(".m-find,.signature-dialog")
      ? []
      : describe(bar, "a");
    const data = { id, tools, sheets: describe(sheets, "s") };
    const next = JSON.stringify(data);
    if (next !== previous) {
      previous = next;
      void request("tools", data);
      update();
    }
  }
  // The editor module is lazy. Stop observing the whole view once its footer has mounted.
  const mount = new MutationObserver(() => {
    if (view.querySelector(".canvas-bar")) {
      mount.disconnect();
      const body = view.querySelector(".canvas-body");
      if (body) mount.observe(body, { childList: true });
      sync();
    }
  });
  if (!view.querySelector(".canvas-bar"))
    mount.observe(view, { childList: true, subtree: true });
  else {
    const body = view.querySelector(".canvas-body");
    if (body) mount.observe(body, { childList: true });
  }
  sync();
  return () => {
    observer.disconnect();
    mount.disconnect();
  };
}
