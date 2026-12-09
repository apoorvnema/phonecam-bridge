<script lang="ts">
  import * as api from "./api";

  let { serial }: { serial: string } = $props();
  let error = $state("");

  const buttons: { key: string; label: string; icon: string }[] = [
    { key: "power", label: "Power", icon: "⏻" },
    { key: "volume_up", label: "Volume up", icon: "🔊" },
    { key: "volume_down", label: "Volume down", icon: "🔉" },
    { key: "back", label: "Back", icon: "◀" },
    { key: "home", label: "Home", icon: "●" },
    { key: "recents", label: "Recent apps", icon: "■" },
    { key: "notifications", label: "Notifications", icon: "🔔" },
  ];

  async function press(key: string) {
    try {
      error = "";
      await api.pressButton(serial, key);
    } catch (e) {
      error = String(e);
    }
  }
</script>

<div class="bar" title={error || undefined}>
  {#each buttons as b (b.key)}
    <button title={b.label} aria-label={b.label} onclick={() => press(b.key)}>{b.icon}</button>
  {/each}
  <button class="close" title="Close the screen view" aria-label="Close" onclick={() => api.hideScreen(serial)}>✕</button>
</div>

<style>
  :global(body) { margin: 0; overflow: hidden; }
  .bar {
    display: flex; flex-direction: column; gap: 4px; padding: 6px;
    height: 100vh; box-sizing: border-box; background: #202124;
  }
  button {
    width: 40px; height: 40px; border: 0; border-radius: 8px; background: transparent;
    color: #e8eaed; font-size: 18px; cursor: pointer; padding: 0;
  }
  button:hover { background: #3c4043; }
  .close { margin-top: auto; font-size: 15px; }
</style>
