// 查词页面的配色、样子，在第一次画出来之前定好（网址里的 theme、mode、bg；见 lookup.js）
(function () {
  var query = new URLSearchParams(location.search);
  var root = document.documentElement;
  root.dataset.theme = query.get('theme') || 'auto';
  root.classList.add(query.get('mode') === 'strip' ? 'mode-strip' : 'mode-page');
  if (query.get('bg') === 'none') root.classList.add('no-bg');
})();
