// 滑块双击恢复默认时，算出「双击之前那一刻」的值，给「撤销」用。
// 双击的头两下按下可能已经把滑块挪了位置，所以要记住每次按下前的值。
// 连击的判断交给系统：鼠标事件的 detail 就是系统按自己的双击速度数出来的第几下，
// detail 为 1（或没有）说明是一串新点击的开头，之前的记录作废。

export function createPressHistory() {
  let values = [];
  return {
    /** 每次按下时（滑块还没动）调用：detail 是这次按下的连击序号，value 是此刻的值 */
    press(detail, value) {
      if (!(detail > 1)) values = [];
      values.push(value);
    },
    /** 双击时调用：返回构成这次双击的两下里，第一下按下前的值；没有记录就用 fallback */
    beforeDoubleClick(fallback) {
      if (values.length >= 2) return values[values.length - 2];
      return values.length ? values[0] : fallback;
    },
  };
}

// 恢复默认后提示条里的「撤销」：之后只要又动过滑块（或又恢复了一次默认），旧的撤销就作废，
// 免得点了把新拖的值盖掉。
export function createResetUndo() {
  let token = 0;
  return {
    /** 恢复默认时调用：返回给提示条用的撤销函数，只在之后没动过滑块时才生效 */
    offer(undo) {
      const mine = ++token;
      return () => {
        if (mine !== token) return;
        token++;
        undo();
      };
    },
    /** 用户又动了滑块时调用：让已发出的撤销失效 */
    invalidate() {
      token++;
    },
  };
}
