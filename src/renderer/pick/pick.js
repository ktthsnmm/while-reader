// 点了小按钮就告诉应用（经由查词小窗那座桥，见 src-tauri/bridge/lookup.js）
document.getElementById('pick').addEventListener('click', () => {
  window.postMessage({ from: 'reader', type: 'pick' }, location.origin && location.origin !== 'null' ? location.origin : '*');
});
if (window.__WR_LANG === 'en') document.getElementById('pick').textContent = 'Aa';
