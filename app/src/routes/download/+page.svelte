<script lang="ts">
  import { api, type Account, type Folder } from "$lib/api";
  import FolderPicker from "$lib/FolderPicker.svelte";

  let accounts = $state<Account[]>([]);
  let email = $state("");
  let folder = $state<Folder | null>(null);

  api.accounts().then((list) => {
    accounts = list.filter((a) => !a.error);
    if (accounts.length) email = accounts[0].email;
  });
</script>

<h1>Tải về</h1>

{#if accounts.length === 0}
  <p style="color: var(--muted)">Cần thêm tài khoản ở trang "Tài khoản" trước.</p>
{:else}
  <label>
    Tài khoản
    <select bind:value={email} onchange={() => (folder = null)}>
      {#each accounts as a (a.email)}<option value={a.email}>{a.email}</option>{/each}
    </select>
  </label>
  <h3>Thư mục nguồn</h3>
  <FolderPicker {email} selected={folder} onselect={(f) => (folder = f)} />
  <p style="color: var(--muted)">Việc tải về sẽ có ở giai đoạn 2.</p>
{/if}

<style>
  label {
    display: flex;
    gap: 0.5rem;
    align-items: center;
  }
  select {
    font: inherit;
    color: inherit;
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 0.4rem;
  }
</style>
