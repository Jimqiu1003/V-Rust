// Installed before deck scripts. Keep keyboard-driven decks in charge of their own transitions.
(() => {
  const keys = new Set();
  const add = EventTarget.prototype.addEventListener;
  EventTarget.prototype.addEventListener = function(type, ...args) {
    if (type === 'keydown' || type === 'keyup') keys.add(type);
    return add.call(this, type, ...args);
  };
  let cached;
  new MutationObserver(()=>{cached=null}).observe(document,{childList:true,subtree:true});
  function slides() {
    if(cached) return cached;
    for (const selector of ['.reveal .slides section', '.slide', '[data-slide]', 'section', '.page']) {
      const nodes = [...document.querySelectorAll(selector)].filter(e => !e.querySelector(selector));
      if (nodes.length) return cached=nodes;
    }
    return cached=[];
  }
  let at = 0, forced = false;
  function position(nodes) {
    let i = nodes.findIndex(e => e.matches('.active,.current,.present,.is-active,[aria-current="true"]'));
    if (i < 0) i = nodes.findIndex(e => {
      const r = e.getBoundingClientRect(), s = getComputedStyle(e);
      return r.width && r.height && r.top <= innerHeight/2 && r.bottom >= innerHeight/2 &&
        r.left <= innerWidth/2 && r.right >= innerWidth/2 && +s.opacity > .5 && s.visibility !== 'hidden';
    });
    return i < 0 ? at : i;
  }
  window.__vrustNavigate = command => {
    const nodes = slides();
    const total = Math.max(1,nodes.length);
    const reveal = window.Reveal;
    const native = reveal && typeof reveal.getCurrentSlide === 'function' && reveal.isReady?.();
    if (!forced) at = native ? nodes.indexOf(reveal.getCurrentSlide()) : position(nodes);
    at = Math.max(0,Math.min(at,total-1));
    const next = command === -1, prev = command === -2;
    const keyboard = keys.size || document.onkeydown || window.onkeydown || document.body?.onkeydown ||
      document.onkeyup || window.onkeyup || document.body?.onkeyup;
    const hidden = !forced && !native && !keyboard && nodes.length &&
      nodes.every(e=>getComputedStyle(e).display==='none');
    if (command !== -3 || hidden) {
      if(command===-3)command=0;
      const target = Math.max(0,Math.min(total-1,next ? at+1 : prev ? at-1 : command));
      if (native) {
        if (next) reveal.next();
        else if (prev) reveal.prev();
        else if (nodes[target]) {
          const {h,v} = reveal.getIndices(nodes[target]);
          reveal.slide(h,v,-1);
        }
      } else if (keyboard) {
        const right = next || (!prev && target > at);
        const key = right ? 'ArrowRight' : 'ArrowLeft';
        const steps = next || prev ? 1 : Math.min(100,Math.abs(at-target));
        for (let i=0; i<steps; i++) {
          for (const type of ['keydown','keyup']) (document.body || document).dispatchEvent(
            new KeyboardEvent(type,{key,code:key,keyCode:right?39:37,which:right?39:37,bubbles:true,cancelable:true}));
        }
      } else if (nodes.length && (target !== at || hidden)) {
        if (nodes[target].getBoundingClientRect().height && document.scrollingElement.scrollHeight > innerHeight*1.5) {
          nodes[target].scrollIntoView({behavior:'smooth'});
        } else {
          forced = true;
          nodes.forEach((e,i) => {
            e.classList.toggle('active',i===target);
            if(i===target) {
              e.style.removeProperty('display');
              if(getComputedStyle(e).display==='none') e.style.setProperty('display','block','important');
              // Preserve author keyframes and transforms on class-driven slides.
              const style=getComputedStyle(e);
              if(style.visibility==='hidden') e.style.setProperty('visibility','visible');
              if(+style.opacity===0 && style.animationName==='none' && style.transitionDuration==='0s')
                e.style.setProperty('opacity','1');
            } else e.style.setProperty('display','none','important');
          });
          at = target;
        }
      }
    }
    if (!forced && command!==-3) at=native ? nodes.indexOf(reveal.getCurrentSlide()) : position(nodes);
    return [Math.max(0,Math.min(at,total-1)),total];
  };
})();
