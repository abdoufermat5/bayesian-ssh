<script lang="ts">
  import { page } from "$app/state";
  import "../app.css";

  let { children } = $props();

  const isTerminalWindow = $derived(page.url.pathname.startsWith("/terminal/"));

  const NON_TEXT_INPUT_TYPES = new Set([
    "button",
    "checkbox",
    "color",
    "file",
    "hidden",
    "image",
    "radio",
    "range",
    "reset",
    "submit",
  ]);

  function isEditableTarget(target: EventTarget | null): boolean {
    const el =
      target instanceof HTMLElement
        ? target
        : target instanceof Node
          ? target.parentElement
          : null;
    if (!el) return false;
    if (el.isContentEditable) return true;
    if (el.tagName === "TEXTAREA") return true;
    if (el.tagName === "INPUT") {
      const type = ((el as HTMLInputElement).type || "text").toLowerCase();
      return !NON_TEXT_INPUT_TYPES.has(type);
    }
    return false;
  }

  function handleContextMenu(event: MouseEvent) {
    if (event.defaultPrevented || isEditableTarget(event.target)) return;
    event.preventDefault();
  }
</script>

<svelte:window oncontextmenu={handleContextMenu} />

{#if isTerminalWindow}
  {@render children?.()}
{:else}
  <div class="flex flex-col w-full h-[100dvh] min-h-0 overflow-hidden">
    {@render children?.()}
  </div>
{/if}
