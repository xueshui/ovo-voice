// OVO 宣传页交互
(function () {
  const nav = document.getElementById('nav');
  const onScroll = () => {
    if (window.scrollY > 8) nav.classList.add('scrolled');
    else nav.classList.remove('scrolled');
  };
  onScroll();
  window.addEventListener('scroll', onScroll, { passive: true });

  // 带锚点打开时直接定位到对应区块
  if (location.hash) {
    const target = document.querySelector(location.hash);
    if (target) target.scrollIntoView({ behavior: 'auto', block: 'start' });
  }

  // 滚动出现
  const items = document.querySelectorAll('.reveal');
  if ('IntersectionObserver' in window) {
    const io = new IntersectionObserver((entries) => {
      entries.forEach((entry) => {
        if (entry.isIntersecting) {
          entry.target.classList.add('in');
          io.unobserve(entry.target);
        }
      });
    }, { rootMargin: '0px 0px -8% 0px', threshold: 0.08 });
    items.forEach((el) => io.observe(el));
  } else {
    items.forEach((el) => el.classList.add('in'));
  }

  // 截图画廊
  const stageImg = document.getElementById('stage-img');
  const stageTitle = document.getElementById('stage-title');
  const stageDesc = document.getElementById('stage-desc');
  const thumbs = document.querySelectorAll('.thumb');

  thumbs.forEach((btn) => {
    btn.addEventListener('click', () => {
      if (btn.classList.contains('active')) return;
      thumbs.forEach((t) => {
        t.classList.remove('active');
        t.setAttribute('aria-selected', 'false');
      });
      btn.classList.add('active');
      btn.setAttribute('aria-selected', 'true');

      stageImg.classList.add('fading');
      const nextSrc = btn.dataset.img;
      const preload = new Image();
      preload.onload = () => {
        stageImg.src = nextSrc;
        stageImg.alt = btn.dataset.title + ' 界面';
        stageTitle.textContent = btn.dataset.title;
        stageDesc.textContent = btn.dataset.desc;
        requestAnimationFrame(() => stageImg.classList.remove('fading'));
      };
      preload.onerror = () => stageImg.classList.remove('fading');
      preload.src = nextSrc;
    });
  });

  // 复制校验和
  const toast = document.getElementById('toast');
  let toastTimer = 0;
  const showToast = (text) => {
    toast.textContent = text;
    toast.classList.add('show');
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => toast.classList.remove('show'), 1800);
  };

  const copyText = async (text) => {
    try {
      if (navigator.clipboard && window.isSecureContext) {
        await navigator.clipboard.writeText(text);
      } else {
        const ta = document.createElement('textarea');
        ta.value = text;
        ta.style.position = 'fixed';
        ta.style.opacity = '0';
        document.body.appendChild(ta);
        ta.select();
        document.execCommand('copy');
        document.body.removeChild(ta);
      }
      showToast('SHA256 已复制');
    } catch (err) {
      showToast('复制失败，请手动选择文本');
    }
  };

  document.querySelectorAll('.copy').forEach((btn) => {
    btn.addEventListener('click', () => copyText(btn.dataset.copy || ''));
  });
})();
