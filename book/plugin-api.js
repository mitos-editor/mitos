hljs.registerLanguage("wit", function (hljs) {
  return {
    name: "WebAssembly Interface Types",
    keywords: {
      $pattern: /%?[a-z][a-z0-9-]*/,
      keyword: "as async constructor enum export flags func import include interface package record resource static type use variant with world",
      built_in: "bool char error-context f32 f64 future list map option result s8 s16 s32 s64 stream string tuple u8 u16 u32 u64 borrow own",
    },
    contains: [
      hljs.C_LINE_COMMENT_MODE,
      hljs.C_BLOCK_COMMENT_MODE,
      { className: "title", begin: /%?[a-z][a-z0-9-]*(?=\s*:\s*(?:async\s+)?func\b)/ },
      { className: "attr", begin: /%?[a-z][a-z0-9-]*(?=\s*:)/ },
    ],
  };
});

(() => {
  for (const heading of document.querySelectorAll(".plugin-api-symbol")) {
    const link = heading.querySelector(".header");
    if (link) {
      link.setAttribute("aria-label", `Link to ${link.textContent}`);
      link.before(...link.childNodes);
      link.textContent = "#";
      link.classList.add("plugin-api-permalink");
      link.addEventListener("click", () => {
        heading.closest(".plugin-api-entry").open = true;
      });
    }
  }

  const openLinkedEntry = () => {
    const target = document.getElementById(window.location.hash.slice(1));
    const entry = target?.closest(".plugin-api-entry");
    if (entry) {
      entry.open = true;
      entry.scrollIntoView();
    }
  };

  window.addEventListener("hashchange", openLinkedEntry);
  document.addEventListener("DOMContentLoaded", openLinkedEntry);
})();
