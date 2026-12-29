<script>
  import { apiPost, toast } from './state.svelte.js';
  import { t } from './i18n.svelte.js';
  import ConfirmDialog from './ConfirmDialog.svelte';

  let { hooks = [], publicUrl = '', onsaved } = $props();

  let form = $state(null); // { adding, name, project, services }
  let confirming = $state(null); // { action: 'remove' | 'renew', hook }
  let revealed = $state(null); // { name, url, token }
  let saving = $state(false);
  let error = $state('');

  const open = (hook) => {
    error = '';
    form = hook
      ? { adding: false, name: hook.name, project: hook.project, services: hook.services }
      : { adding: true, name: '', project: '', services: '' };
  };

  // getRandomValues, unlike randomUUID, also works over plain http.
  const newToken = () =>
    Array.from(crypto.getRandomValues(new Uint8Array(32)), (byte) => byte.toString(16).padStart(2, '0')).join('');

  const address = (name) =>
    `${(publicUrl || location.origin).replace(/\/$/, '')}/api/webhooks/trigger/${encodeURIComponent(name)}`;

  async function send(fields) {
    saving = true;
    error = '';
    try {
      const result = await apiPost('/api/settings/general', fields);
      await onsaved(result?.note);
      return true;
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
      return false;
    } finally {
      saving = false;
    }
  }

  const fieldsOf = (hook, token = '') => ({
    webhook_name: hook.name,
    webhook_project: hook.project,
    webhook_services: hook.services,
    webhook_token: token,
  });

  async function submit(event) {
    event.preventDefault();
    if (saving) return;
    const hook = { ...form, name: form.name.trim() };
    if (!hook.name) {
      error = t('webhooks.name_required');
      return;
    }
    if (hook.adding && hooks.some((existing) => existing.name === hook.name)) {
      error = t('webhooks.exists');
      return;
    }
    const token = hook.adding ? newToken() : '';
    if (await send(fieldsOf(hook, token))) {
      if (hook.adding) revealed = { name: hook.name, url: address(hook.name), token };
      form = null;
    }
  }

  async function confirmed() {
    const { action, hook } = confirming;
    confirming = null;
    if (action === 'remove') {
      if (await send({ webhook_name: hook.name, webhook_remove: 'yes' })) {
        if (revealed?.name === hook.name) revealed = null;
        if (form?.name === hook.name) form = null;
      }
      return;
    }
    const token = newToken();
    if (await send(fieldsOf(hook, token))) revealed = { name: hook.name, url: address(hook.name), token };
  }

  const command = $derived(revealed ? `curl -X POST ${revealed.url} -H "x-dozy-token: ${revealed.token}"` : '');

  async function copy(text) {
    try {
      await navigator.clipboard.writeText(text);
      toast(t('webhooks.copied'));
    } catch {
      // No clipboard over plain http: the text stays selectable.
      toast(t('webhooks.copy_failed'), 'error');
    }
  }
</script>

{#if revealed}
  <div class="reveal" role="status">
    <p><b>{t('webhooks.reveal_title', { name: revealed.name })}</b> {t('webhooks.reveal_once')}</p>
    {#each [[t('webhooks.url'), revealed.url], [t('webhooks.token'), revealed.token], [t('webhooks.command'), command]] as [label, text] (label)}
      <div class="copy">
        <span>{label}</span>
        <code>{text}</code>
        <button class="btn" type="button" onclick={() => copy(text)}>{t('webhooks.copy')}</button>
      </div>
    {/each}
    <button class="btn" type="button" onclick={() => (revealed = null)}>{t('webhooks.done')}</button>
  </div>
{/if}

{#if hooks.length}
  <ul class="rows">
    {#each hooks as hook (hook.name)}
      <li>
        <div>
          <b>{hook.name}</b>
          <span class="note">{hook.project} — {hook.services}</span>
        </div>
        <div class="btns">
          <button class="btn" type="button" disabled={saving} onclick={() => open(hook)}>{t('webhooks.edit')}</button>
          <button class="btn" type="button" disabled={saving} onclick={() => (confirming = { action: 'renew', hook })}>{t('webhooks.renew')}</button>
          <button class="btn text" type="button" disabled={saving} onclick={() => (confirming = { action: 'remove', hook })}>{t('webhooks.remove')}</button>
        </div>
      </li>
    {/each}
  </ul>
{:else if !form}
  <p class="note">{t('webhooks.empty')}</p>
{/if}

{#if error}
  <p class="alert" role="alert">{error}</p>
{/if}

{#if form}
  <form class="more" onsubmit={submit}>
    <div class="f">
      <label for="webhook_name">{t('settings.general.webhookName')}</label>
      <input id="webhook_name" bind:value={form.name} disabled={!form.adding} required spellcheck="false" autocomplete="off" />
      {#if form.adding}<span class="note">{t('webhooks.name_note')}</span>{/if}
    </div>
    <div class="f">
      <label for="webhook_project">{t('settings.general.webhookProject')}</label>
      <input id="webhook_project" bind:value={form.project} required spellcheck="false" autocomplete="off" />
    </div>
    <div class="f">
      <label for="webhook_services">{t('settings.general.webhookServices')}</label>
      <input id="webhook_services" bind:value={form.services} required spellcheck="false" autocomplete="off" />
      <span class="note">{t('webhooks.services_note')}</span>
    </div>
    <div class="btns">
      <button class="btn primary" type="submit" disabled={saving}>
        {#if saving}{t('settings.saving')}{:else if form.adding}{t('webhooks.create')}{:else}{t('settings.save')}{/if}
      </button>
      <button class="btn" type="button" disabled={saving} onclick={() => { form = null; error = ''; }}>{t('common.cancel')}</button>
    </div>
  </form>
{:else}
  <p class="more"><button class="btn" type="button" onclick={() => open(null)}>{t('webhooks.add')}</button></p>
{/if}

{#if confirming}
  <ConfirmDialog
    title={t(`webhooks.${confirming.action}_title`, { name: confirming.hook.name })}
    text={t(`webhooks.${confirming.action}_text`)}
    confirmLabel={t(`webhooks.${confirming.action}`)}
    onconfirm={confirmed}
    oncancel={() => (confirming = null)}
  />
{/if}
