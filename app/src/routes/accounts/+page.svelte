<script lang="ts">
  import { api, formatBytes, type Account, type SharedDrive } from "$lib/api";

  let accounts = $state<Account[] | null>(null);
  let error = $state("");
  let adding = $state(false);
  let confirmRemove = $state<string | null>(null);
  let drives = $state<Record<string, SharedDrive[] | string>>({});

  async function refresh() {
    error = "";
    try {
      accounts = await api.accounts();
    } catch (e) {
      error = String(e);
    }
  }

  async function add() {
    adding = true;
    error = "";
    try {
      await api.addAccount();
      await refresh();
    } catch (e) {
      error = String(e);
    } finally {
      adding = false;
    }
  }

  async function remove(email: string) {
    confirmRemove = null;
    try {
      await api.removeAccount(email);
      await refresh();
    } catch (e) {
      error = String(e);
    }
  }

  async function toggleDrives(email: string) {
    if (drives[email]) {
      delete drives[email];
      return;
    }
    try {
      drives[email] = await api.sharedDrives(email);
    } catch (e) {
      drives[email] = String(e);
    }
  }

  refresh();
</script>

<div class="head">
  <h1>Tài khoản</h1>
  <button class="primary" onclick={add} disabled={adding}>
    {adding ? "Đang chờ đăng nhập trên trình duyệt…" : "+ Thêm tài khoản"}
  </button>
</div>
{#if error}<p class="err">{error}</p>{/if}

{#if accounts === null}
  <p class="muted">Đang tải…</p>
{:else if accounts.length === 0}
  <p class="muted">Chưa có tài khoản nào. Bấm "Thêm tài khoản" để đăng nhập Google.</p>
{:else}
  <div class="list">
    {#each accounts as a (a.email)}
      <div class="card">
        <div class="top">
          {#if a.photoLink}
            <img src={a.photoLink} alt="" referrerpolicy="no-referrer" />
          {:else}
            <div class="avatar">{a.email[0].toUpperCase()}</div>
          {/if}
          <div class="info">
            <div class="name">{a.displayName || a.email}</div>
            <div class="muted">{a.email}</div>
          </div>
          {#if a.error}
            <span class="badge bad">Lỗi</span>
          {:else}
            <span class="badge ok">Đang hoạt động</span>
          {/if}
        </div>

        {#if a.error}
          <p class="err">{a.error}</p>
        {:else}
          <div class="usage">
            <span>
              Đã dùng {formatBytes(a.usage)} / {a.limit === null ? "không giới hạn" : formatBytes(a.limit)}
            </span>
            {#if a.limit}
              <div class="bar"><div style="width: {Math.min(100, (a.usage / a.limit) * 100)}%"></div></div>
            {/if}
          </div>
        {/if}

        <div class="actions">
          <button onclick={() => toggleDrives(a.email)} disabled={!!a.error}>
            {drives[a.email] ? "Ẩn Drive dùng chung" : "Drive dùng chung"}
          </button>
          {#if a.error}
            <button onclick={add} disabled={adding}>Đăng nhập lại</button>
          {/if}
          {#if confirmRemove === a.email}
            <span>Xoá tài khoản này?</span>
            <button class="danger" onclick={() => remove(a.email)}>Xoá</button>
            <button onclick={() => (confirmRemove = null)}>Huỷ</button>
          {:else}
            <button onclick={() => (confirmRemove = a.email)}>Xoá tài khoản</button>
          {/if}
        </div>

        {#if typeof drives[a.email] === "string"}
          <p class="err">{drives[a.email]}</p>
        {:else if drives[a.email]}
          {@const list = drives[a.email] as SharedDrive[]}
          {#if list.length === 0}
            <p class="muted">Không có Drive dùng chung.</p>
          {:else}
            <ul>
              {#each list as d (d.id)}<li>🗄️ {d.name}</li>{/each}
            </ul>
          {/if}
        {/if}
      </div>
    {/each}
  </div>
{/if}

<style>
  .head {
    display: flex;
    justify-content: space-between;
    align-items: center;
  }
  .list {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(360px, 1fr));
    gap: 1rem;
  }
  .card {
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 1rem;
    display: flex;
    flex-direction: column;
    gap: 0.75rem;
  }
  .top {
    display: flex;
    align-items: center;
    gap: 0.75rem;
  }
  img,
  .avatar {
    width: 44px;
    height: 44px;
    border-radius: 50%;
  }
  .avatar {
    background: var(--accent);
    color: white;
    display: grid;
    place-items: center;
    font-weight: 600;
  }
  .info {
    flex: 1;
    min-width: 0;
  }
  .name {
    font-weight: 600;
  }
  .badge {
    font-size: 0.8rem;
    padding: 2px 8px;
    border-radius: 999px;
  }
  .badge.ok {
    background: #d6f2df;
    color: #1d6b38;
  }
  .badge.bad {
    background: #fbdcdc;
    color: #9b1c1c;
  }
  .usage {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .bar {
    height: 6px;
    background: var(--border);
    border-radius: 3px;
    overflow: hidden;
  }
  .bar div {
    height: 100%;
    background: var(--accent);
  }
  .actions {
    display: flex;
    gap: 0.5rem;
    align-items: center;
    flex-wrap: wrap;
  }
  .danger {
    background: var(--danger);
    border-color: var(--danger);
    color: white;
  }
  ul {
    margin: 0;
    padding-left: 1rem;
    list-style: none;
  }
  .muted {
    color: var(--muted);
    margin: 0;
  }
  .err {
    color: var(--danger);
    margin: 0;
  }
</style>
