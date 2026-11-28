<script lang="ts">
  import { page } from "$app/state";
  let { children } = $props();

  const nav = [
    { href: "/", label: "Trang chủ" },
    { href: "/download", label: "Tải về" },
    { href: "/copy", label: "Sao chép" },
    { href: "/upload", label: "Tải lên" },
    { href: "/sync", label: "Đồng bộ" },
    { href: "/accounts", label: "Tài khoản" },
    { href: "/settings", label: "Cài đặt" },
  ];
</script>

<div class="app">
  <nav>
    <div class="brand">Drive Manager</div>
    {#each nav as n}
      <a href={n.href} class:active={page.url.pathname === n.href}>{n.label}</a>
    {/each}
  </nav>
  <main>{@render children()}</main>
</div>

<style>
  :global(:root) {
    --bg: #f6f7f9;
    --panel: #ffffff;
    --text: #1d2330;
    --muted: #6b7280;
    --border: #d9dde3;
    --accent: #2f6fde;
    --accent-bg: #dfe9fb;
    --danger: #c62828;
    color-scheme: light dark;
    font-family: "Segoe UI", -apple-system, BlinkMacSystemFont, Inter, sans-serif;
    font-size: 15px;
    color: var(--text);
    background: var(--bg);
  }
  @media (prefers-color-scheme: dark) {
    :global(:root) {
      --bg: #16181d;
      --panel: #1f2228;
      --text: #e6e8eb;
      --muted: #9aa1ac;
      --border: #343842;
      --accent: #5b8ff0;
      --accent-bg: #26344f;
      --danger: #ef6b6b;
    }
  }
  :global(body) {
    margin: 0;
  }
  :global(input),
  :global(button) {
    font: inherit;
    color: inherit;
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 0.4rem 0.7rem;
  }
  :global(button) {
    cursor: pointer;
  }
  :global(button:disabled) {
    opacity: 0.5;
    cursor: default;
  }
  :global(button.primary) {
    background: var(--accent);
    border-color: var(--accent);
    color: white;
  }
  :global(h1) {
    font-size: 1.4rem;
    margin: 0 0 1rem;
  }
  .app {
    display: flex;
    min-height: 100vh;
  }
  nav {
    width: 190px;
    flex-shrink: 0;
    background: var(--panel);
    border-right: 1px solid var(--border);
    padding: 1rem 0.5rem;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .brand {
    font-weight: 600;
    padding: 0 0.75rem 1rem;
  }
  nav a {
    color: inherit;
    text-decoration: none;
    padding: 0.5rem 0.75rem;
    border-radius: 6px;
  }
  nav a:hover {
    background: var(--bg);
  }
  nav a.active {
    background: var(--accent-bg);
    font-weight: 600;
  }
  main {
    flex: 1;
    padding: 1.5rem 2rem;
    min-width: 0;
  }
</style>
