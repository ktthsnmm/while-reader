// 自测页：从词库里抽一批出来考自己，看看到底记住了多少。
//
// 两种题型（出题在 shared/quiz.js）：回想——只给正面，想好了再看答案，自己说记得不记得；选择——从四个释义里挑。
// 考完只是给个结果。眼熟不眼熟仍然由用户自己说了算：结果页上有按钮可以把答对的标成已眼熟、把答错的标回未眼熟，不点就什么都不改。

import { STATE } from '../../shared/defaults.js';
import { L, plural } from '../../shared/i18n.js';
import { buildQuiz } from '../../shared/quiz.js';
import { button, clear, formatNumber, h, hasOpenModal, icon, iconButton, segmented, select, toast } from './dom.js';

const ALL_DECKS = '__enabled__';
const SCOPES = [
  { value: 'unfamiliar', label: L('未眼熟', 'Not familiar yet') },
  { value: 'familiar', label: L('已眼熟', 'Familiar') },
  { value: 'all', label: L('全部', 'All') },
];
const MODES = [
  { value: 'recall', label: L('回想', 'Recall'), title: L('只给正面，想好了再看答案，自己说记得不记得', 'Shows only the front. Think first, then reveal the answer and say whether you remembered') },
  { value: 'choice', label: L('选择题', 'Multiple choice'), title: L('从四个释义里挑对的那个', 'Pick the right meaning out of four') },
];
const COUNTS = [
  { value: 10, label: L('10 题', '10 questions') },
  { value: 20, label: L('20 题', '20 questions') },
  { value: 50, label: L('50 题', '50 questions') },
  { value: 0, label: L('全部', 'All') },
];
const OPTION_MAX_CHARS = 90;

/** 上一次选的出题方式：换到别的页再回来还在 */
const remembered = { deck: ALL_DECKS, scope: 'unfamiliar', mode: 'recall', count: 20 };

/** 考到一半（或者刚考完还在看结果）的那一场：换到别的页再回来接着来。应用重启就没有了 */
let saved = null;

const clip = (text, max) => {
  const chars = [...String(text || '').replace(/\s+/g, ' ').trim()];
  return chars.length > max ? `${chars.slice(0, max - 1).join('')}…` : chars.join('');
};

export function mountQuizView(root, ctx) {
  const body = h('div', { class: 'quiz' });
  root.append(h('div', { class: 'page-head' }, h('h1', null, L('自测', 'Quiz'))), body);

  /** 正在考的这一场；null 是还在选怎么考 */
  let run = null;
  /** 当前画面上能用键盘做的事：键 → 动作 */
  let keys = {};
  let destroyed = false;

  const onKey = (event) => {
    // 按住不放时的连发不算：不然按一下「看答案」稍微久一点，就连着把「记得」也按了
    if (hasOpenModal() || event.repeat || event.metaKey || event.ctrlKey || event.altKey || event.isComposing) return;
    if (/^(INPUT|TEXTAREA|SELECT)$/.test(event.target?.tagName ?? '')) return;
    const action = keys[event.key === ' ' ? 'Space' : event.key];
    if (!action) return;
    event.preventDefault();
    action();
  };
  window.addEventListener('keydown', onKey);

  const hint = (text) => h('span', { class: 'quiz-key' }, text);

  // ───────────────────────── 选怎么考 ─────────────────────────

  /** 选怎么考的那一页是照着怎样的词库列表画的：列表没变就不重画（弹幕每飘一条都会推一次状态过来） */
  let setupKey = '';
  const deckKey = () => JSON.stringify(ctx.getState().decks.map((d) => [d.id, d.name, d.enabled, d.counts.total, d.counts.unfamiliar]));

  function showSetup() {
    run = null;
    saved = null;
    setupKey = deckKey();
    keys = { Enter: () => start() };
    const decks = ctx.getState().decks.filter((d) => d.counts.total > 0);
    if (!decks.some((d) => d.id === remembered.deck)) remembered.deck = ALL_DECKS;
    const enabled = decks.filter((d) => d.enabled);
    clear(body);
    if (!decks.length) {
      body.append(h('div', { class: 'empty' }, h('h2', null, L('还没有可以考的内容', 'Nothing to quiz yet')), h('p', null, L('先导入或者添加一些卡片。', 'Import or add some cards first.'))));
      return;
    }
    const note = h('div', { class: 'quiz-note' });
    const describe = () => {
      const chosen = remembered.deck === ALL_DECKS ? enabled : decks.filter((d) => d.id === remembered.deck);
      const total = chosen.reduce((n, d) => n + d.counts.total, 0);
      const unfamiliar = chosen.reduce((n, d) => n + d.counts.unfamiliar, 0);
      const pool = remembered.scope === 'all' ? total : remembered.scope === 'unfamiliar' ? unfamiliar : total - unfamiliar;
      const pick = remembered.count && remembered.count < pool;
      note.textContent = pool
        ? L(
            `这个范围里有 ${formatNumber(pool)} 条，随机抽${pick ? ` ${remembered.count} 条` : '全部'}。`,
            `${formatNumber(pool)} ${plural(pool, 'card')} in this range. ${pick ? `${remembered.count} will be picked at random.` : 'All of them will be used.'}`,
          )
        : L('这个范围里没有卡片，换一个范围试试。', 'No cards in this range. Try a different one.');
    };
    const row = (label, control) => h('div', { class: 'quiz-row' }, h('span', null, label), control);
    body.append(
      h(
        'div',
        { class: 'quiz-setup' },
        h('p', { class: 'quiz-lead' }, L('抽一批出来考考自己。考完只是给个结果：要不要把它们标成已眼熟，还是你说了算。', 'Draw a batch and test yourself. You only get a result at the end. Whether to mark cards as familiar is still up to you.')),
        h(
          'div',
          { class: 'set-card quiz-card' },
          row(
            L('考哪个词库', 'Deck'),
            select(
              [{ value: ALL_DECKS, label: L(`启用的词库（${enabled.length} 个）`, `Enabled decks (${enabled.length})`) }, ...decks.map((d) => ({ value: d.id, label: d.name }))],
              remembered.deck,
              (value) => {
                remembered.deck = value;
                describe();
              },
              L('考哪个词库', 'Deck'),
            ),
          ),
          row(
            L('考哪些', 'Cards'),
            segmented(SCOPES, remembered.scope, (value) => {
              remembered.scope = value;
              describe();
            }),
          ),
          row(L('题型', 'Question type'), segmented(MODES, remembered.mode, (value) => (remembered.mode = value))),
          row(
            L('题数', 'Questions'),
            segmented(COUNTS, remembered.count, (value) => {
              remembered.count = value;
              describe();
            }),
          ),
        ),
        note,
        h('div', { class: 'quiz-actions' }, button(L('开始', 'Start'), { kind: 'primary', iconName: 'play', onClick: () => start() })),
      ),
    );
    describe();
  }

  /** 把选中的词库里的卡片都取来（带着是哪个词库的、用什么语言读）。 */
  async function loadCards() {
    const decks = ctx.getState().decks.filter((d) => (remembered.deck === ALL_DECKS ? d.enabled : d.id === remembered.deck));
    const lists = await Promise.all(decks.map((d) => ctx.call('getCards', d.id)));
    return lists.flatMap((cards, i) => cards.map((card) => ({ ...card, deckId: decks[i].id, deckName: decks[i].name, color: decks[i].color })));
  }

  async function start(only) {
    let cards;
    try {
      cards = Array.isArray(only) ? only : await loadCards();
    } catch {
      return;
    }
    if (destroyed) return;
    const { questions, reason } = buildQuiz(cards, Array.isArray(only) ? { scope: 'all', mode: remembered.mode, count: 0 } : remembered);
    if (!questions.length) {
      toast(reason === 'few'
        ? L('选择题要有至少四个不一样的释义才出得了，这个范围里不够。换成「回想」，或者换个范围。', 'Multiple choice needs at least four different meanings, and this range does not have enough. Switch to Recall, or pick a different range.')
        : L('这个范围里没有卡片，换一个范围试试。', 'No cards in this range. Try a different one.'), {
        kind: 'error',
        duration: 6000,
      });
      return;
    }
    // 选择题的干扰项要从全部卡片里找：只重考答错的那几条时也一样
    run = { questions, index: 0, results: [], startedAt: Date.now(), cards: Array.isArray(only) ? run?.cards ?? cards : cards };
    if (Array.isArray(only) && remembered.mode === 'choice') {
      const again = buildQuiz(run.cards, { scope: 'all', mode: 'choice', count: 0 }).questions;
      const wanted = new Set(only.map((c) => c.id));
      run.questions = again.filter((q) => wanted.has(q.card.id));
      if (!run.questions.length) run.questions = questions;
    }
    showQuestion();
  }

  // ───────────────────────── 一道题 ─────────────────────────

  /** 进度条：一题一格，记得（答对）的和不记得（答错）的颜色不一样，还没做的空着。 */
  function progressBar() {
    const { questions, results } = run;
    return h(
      'div',
      { class: `quiz-bar ${questions.length > 60 ? 'dense' : ''}`, role: 'img', 'aria-label': L(`答对 ${results.filter((r) => r.correct).length}，答错 ${results.filter((r) => !r.correct).length}`, `${results.filter((r) => r.correct).length} correct, ${results.filter((r) => !r.correct).length} wrong`) },
      questions.map((_, i) => h('span', { class: `quiz-seg ${i < results.length ? (results[i].correct ? 'is-right' : 'is-wrong') : ''}` })),
    );
  }

  function head() {
    const { questions, index } = run;
    return h(
      'div',
      { class: 'quiz-progress' },
      h('span', null, `${index + 1} / ${questions.length}`),
      progressBar(),
      h('button', { class: 'link-btn', type: 'button', onClick: () => (run.results.length ? showResult() : showSetup()) }, L('结束', 'End')),
    );
  }

  function frontOf(card, { reading }) {
    return h(
      'div',
      { class: 'quiz-front' },
      h('div', { class: 'quiz-deck' }, h('span', { class: 'deck-dot', style: { background: card.color } }), card.deckName),
      h('div', { class: 'quiz-word' }, card.front, iconButton('volume', L('读一遍', 'Read aloud'), () => ctx.api.speakCard(card.id).catch(() => {}))),
      reading && card.reading ? h('div', { class: 'quiz-reading' }, card.reading) : null,
    );
  }

  const detail = (card) =>
    [card.example ? h('div', { class: 'quiz-example' }, card.example) : null, card.note ? h('div', { class: 'quiz-notes' }, card.note) : null].filter(Boolean);

  /** 这一题答得怎么样记下来（选择题一选就记：选完没点「下一题」就结束的，这一题也算数）。 */
  function record(correct) {
    run.results.push({ card: run.questions[run.index].card, correct });
  }

  function answer(correct) {
    record(correct);
    advance();
  }

  function advance() {
    run.index++;
    if (run.index >= run.questions.length) showResult();
    else showQuestion();
  }

  function showQuestion() {
    saved = run;
    const question = run.questions[run.index];
    // 开考时把这一轮所有单词的朗读音频先取回来存着；之后每换一题再打一声招呼，让耳机一直醒着。
    // 这样看答案时张口就读，不用等音频、也不用等耳机醒过来
    ctx.api.prepareSpeech(run.index === 0 ? run.questions.map((q) => q.card.id) : []).catch(() => {});
    if (question.options) showChoice(question);
    else showRecall(question);
  }

  function showRecall({ card }) {
    const reveal = () => {
      // 看答案的同时把单词读一遍（只读单词）
      ctx.api.speakCard(card.id).catch(() => {});
      keys = { ArrowLeft: () => answer(false), 1: () => answer(false), ArrowRight: () => answer(true), 2: () => answer(true) };
      clear(body).append(
        head(),
        h(
          'div',
          { class: 'quiz-stage' },
          frontOf(card, { reading: true }),
          h('div', { class: 'quiz-back' }, card.back || h('span', { class: 'muted' }, L('（这张卡片没有填背面）', '(this card has no back)'))),
          ...detail(card),
        ),
        h(
          'div',
          { class: 'quiz-actions' },
          h('button', { class: 'btn quiz-no', type: 'button', onClick: () => answer(false) }, icon('x'), h('span', null, L('不记得', 'Forgot')), hint('←')),
          h('button', { class: 'btn primary', type: 'button', onClick: () => answer(true) }, icon('check'), h('span', null, L('记得', 'Remembered')), hint('→')),
        ),
      );
    };
    keys = { ArrowRight: reveal, Enter: reveal };
    clear(body).append(
      head(),
      // 读音也是要回想的一部分，看答案时才给
      h('div', { class: 'quiz-stage' }, frontOf(card, { reading: false }), h('div', { class: 'quiz-think' }, L('先想一想：怎么读、什么意思。', 'Think first: how is it read, and what does it mean?'))),
      h('div', { class: 'quiz-actions' }, h('button', { class: 'btn primary', type: 'button', onClick: reveal }, h('span', null, L('看答案', 'Show answer')), hint('→'))),
    );
  }

  function showChoice({ card, options, answer: right }) {
    const buttons = options.map((text, i) =>
      h('button', { class: 'quiz-option', type: 'button', onClick: () => choose(i) }, h('span', { class: 'quiz-key' }, String(i + 1)), h('span', null, clip(text, OPTION_MAX_CHARS))),
    );
    const after = h('div', { class: 'quiz-after' });
    const choose = (picked) => {
      const correct = picked === right;
      buttons.forEach((btn, i) => {
        btn.disabled = true;
        if (i === right) btn.classList.add('is-right');
        else if (i === picked) btn.classList.add('is-wrong');
      });
      record(correct);
      body.querySelector('.quiz-bar')?.replaceWith(progressBar());
      const next = advance;
      keys = { ArrowRight: next, Enter: next };
      after.append(...detail(card), h('div', { class: 'quiz-actions' }, h('button', { class: 'btn primary', type: 'button', onClick: next }, h('span', null, L('下一题', 'Next')), hint('→'))));
    };
    keys = Object.fromEntries(options.map((_, i) => [String(i + 1), () => choose(i)]));
    clear(body).append(head(), h('div', { class: 'quiz-stage' }, frontOf(card, { reading: true }), h('div', { class: 'quiz-options' }, buttons), after));
  }

  // ───────────────────────── 结果 ─────────────────────────

  function showResult() {
    saved = run;
    run.done = true;
    const { results, questions } = run;
    const right = results.filter((r) => r.correct);
    const wrong = results.filter((r) => !r.correct);
    run.endedAt ??= Date.now();
    const seconds = Math.max(1, Math.round((run.endedAt - run.startedAt) / 1000));
    const percent = Math.round((right.length / results.length) * 100);
    keys = {};

    // 眼熟不眼熟由用户自己定：这里只是把按钮递到手边
    const toMark = right.filter((r) => r.card.state !== STATE.FAMILIAR);
    const toUnmark = wrong.filter((r) => r.card.state === STATE.FAMILIAR);
    const mark = async (list, state, done) => {
      const byDeck = new Map();
      for (const { card } of list) byDeck.set(card.deckId, [...(byDeck.get(card.deckId) ?? []), card.id]);
      try {
        for (const [deckId, ids] of byDeck) await ctx.call('setCardsState', deckId, ids, state);
      } catch {
        return;
      }
      for (const { card } of list) card.state = state;
      toast(done);
      if (!destroyed) showResult();
    };

    clear(body).append(
      h(
        'div',
        { class: 'quiz-result' },
        h('div', { class: 'quiz-score' }, h('strong', null, `${percent}%`), h('span', null, L(`答对 ${right.length} / ${results.length}`, `${right.length} / ${results.length} correct`))),
        progressBar(),
        h(
          'div',
          { class: 'quiz-note' },
          L(
            `用了 ${seconds >= 60 ? `${Math.floor(seconds / 60)} 分 ${seconds % 60} 秒` : `${seconds} 秒`}${results.length < questions.length ? `，还有 ${questions.length - results.length} 题没做` : ''}。`,
            `Took ${seconds >= 60 ? `${Math.floor(seconds / 60)} min ${seconds % 60} s` : `${seconds} s`}${results.length < questions.length ? `, ${questions.length - results.length} ${plural(questions.length - results.length, 'question')} left unanswered` : ''}.`,
          ),
        ),
        h(
          'div',
          { class: 'quiz-actions' },
          wrong.length ? button(L(`重考答错的 ${wrong.length} 条`, `Retry the ${wrong.length} wrong ${plural(wrong.length, 'card')}`), { kind: 'primary', iconName: 'reset', onClick: () => start(wrong.map((r) => r.card)) }) : null,
          button(L('再来一批', 'Another batch'), { kind: wrong.length ? '' : 'primary', onClick: () => start() }),
          button(L('换个考法', 'Change setup'), { onClick: showSetup }),
        ),
        toMark.length || toUnmark.length
          ? h(
              'div',
              { class: 'quiz-actions quiz-marks' },
              toMark.length
                ? button(L(`把答对的 ${toMark.length} 条标成已眼熟`, `Mark the ${toMark.length} correct ${plural(toMark.length, 'card')} as familiar`), {
                    iconName: 'checkCircle',
                    onClick: () => mark(toMark, STATE.FAMILIAR, L(`已把 ${toMark.length} 条标成已眼熟`, `Marked ${toMark.length} ${plural(toMark.length, 'card')} as familiar`)),
                  })
                : null,
              toUnmark.length
                ? button(L(`把答错的 ${toUnmark.length} 条标回未眼熟`, `Mark the ${toUnmark.length} wrong ${plural(toUnmark.length, 'card')} as not familiar yet`), {
                    iconName: 'reset',
                    onClick: () => mark(toUnmark, STATE.LEARNING, L(`已把 ${toUnmark.length} 条标回未眼熟`, `Marked ${toUnmark.length} ${plural(toUnmark.length, 'card')} as not familiar yet`)),
                  })
                : null,
            )
          : null,
        wrong.length ? list(L('答错的', 'Wrong'), wrong) : h('div', { class: 'quiz-note' }, L('全对。', 'All correct.')),
        right.length && wrong.length ? list(L('答对的', 'Correct'), right) : null,
      ),
    );
  }

  function list(title, results) {
    return h(
      'div',
      { class: 'set-section' },
      h('h3', null, L(`${title}（${results.length}）`, `${title} (${results.length})`)),
      h(
        'div',
        { class: 'set-card quiz-list' },
        results.map(({ card }) =>
          h(
            'div',
            { class: 'quiz-item' },
            h('span', { class: 'quiz-item-front' }, card.front),
            card.reading ? h('span', { class: 'quiz-item-reading' }, card.reading) : null,
            h('span', { class: 'quiz-item-back' }, clip(card.back, 120)),
            card.state === STATE.FAMILIAR ? h('span', { class: 'badge' }, L('已眼熟', 'Familiar')) : null,
          ),
        ),
      ),
    );
  }

  // 上一场还没考完（或者结果还没看完）：接着来
  if (saved) {
    run = saved;
    // 选择题选完了还没点「下一题」就离开的：那一题已经记过了，从下一题接着
    if (!run.done && run.results.length > run.index) run.index = run.results.length;
    if (run.done || run.index >= run.questions.length) showResult();
    else showQuestion();
  } else {
    showSetup();
  }
  return {
    // 考到一半时词库有变化不重画（题目是开考那一刻抽好的）；还在选怎么考的话跟着更新词库列表
    update() {
      if (!run && !destroyed && deckKey() !== setupKey) showSetup();
    },
    destroy() {
      destroyed = true;
      window.removeEventListener('keydown', onKey);
    },
  };
}
