'use strict';
const byId = id => document.getElementById(id);
const form = byId('generator');
const file = byId('file');
const records = byId('records');
const download = byId('download');
const error = byId('error');
const statusText = byId('status');
const submit = byId('generate');
let downloadUrl = null;
let revision = 0;
let pending = null;
let fileRevision = 0;

function clearResult() {
  revision += 1;
  if (pending) pending.abort();
  pending = null;
  submit.disabled = false;
  if (downloadUrl) URL.revokeObjectURL(downloadUrl);
  downloadUrl = null;
  download.hidden = true;
  download.removeAttribute('href');
  byId('markdown').textContent = '';
  byId('digest').textContent = '—';
  byId('contributors').textContent = '—';
  statusText.textContent = '等待生成';
  error.textContent = '';
  error.hidden = true;
}

function showError(message) {
  error.textContent = message;
  error.hidden = false;
  statusText.textContent = '未生成，请检查输入';
}

form.addEventListener('input', event => {
  if (event.target === records) fileRevision += 1;
  clearResult();
});

file.addEventListener('change', async () => {
  const selected = file.files[0];
  const token = ++fileRevision;
  clearResult();
  if (!selected) return;
  records.value = '';
  if (selected.size > 65536) {
    showError('文件超过 64 KiB，请缩小输入。');
    return;
  }
  try {
    const bytes = await selected.arrayBuffer();
    if (token !== fileRevision) return;
    records.value = new TextDecoder('utf-8', {fatal: true}).decode(bytes);
    clearResult();
    statusText.textContent = '已导入 ' + selected.name + '，请生成发布说明';
  } catch {
    if (token === fileRevision) showError('文件读取失败，请选择 UTF-8 编码的 JSON 文件。');
  }
});

form.addEventListener('submit', async event => {
  event.preventDefault();
  clearResult();
  const token = revision;
  const values = Object.fromEntries(new FormData(form));
  const payload = JSON.stringify(values);
  if (new TextEncoder().encode(payload).length > 65536) {
    showError('请求体超过 64 KiB，请缩小输入。');
    return;
  }
  pending = new AbortController();
  submit.disabled = true;
  statusText.textContent = '正在生成…';
  try {
    const response = await fetch('/api/generate', {
      method: 'POST',
      headers: {'Content-Type': 'application/json'},
      body: payload,
      signal: pending.signal
    });
    const result = await response.json();
    if (token !== revision) return;
    if (!response.ok) {
      showError(response.status === 413 ? '请求体超过 64 KiB。' : result.error || '生成失败');
      return;
    }
    byId('markdown').textContent = result.body;
    byId('digest').textContent = result.digest;
    byId('contributors').textContent = result.contributors.map(name => '@' + name).join(', ') || '无';
    const bytes = new TextEncoder().encode(result.body);
    downloadUrl = URL.createObjectURL(new Blob([bytes], {type: 'text/markdown;charset=utf-8'}));
    download.href = downloadUrl;
    download.download = 'release-' + values.version + '.md';
    download.hidden = false;
    statusText.textContent = '已生成 · 去重后 ' + result.count + ' 条记录 · ' + result.contributors.length + ' 位贡献者';
  } catch (err) {
    if (token === revision && err.name !== 'AbortError') showError('生成请求失败，请检查服务后重试。');
  } finally {
    if (token === revision) {
      pending = null;
      submit.disabled = false;
    }
  }
});
