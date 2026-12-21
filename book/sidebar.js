(() => {
  const chapters = document.querySelector("#mdbook-sidebar .chapter");
  if (!chapters) return;

  const active = chapters.querySelector("a.active");
  active?.setAttribute("aria-current", "page");

  let groupId = 0;
  function addToggle(row, list, label, expanded) {
    const button = document.createElement("button");
    button.type = "button";
    list.id = `sidebar-group-${++groupId}`;
    button.setAttribute("aria-controls", list.id);
    const key = "mitos-sidebar:" + label;
    try {
      const saved = localStorage.getItem(key);
      if (saved !== null) expanded = saved === "true";
    } catch {
      // Storage may be disabled.
    }

    function show(open) {
      list.hidden = !open;
      button.setAttribute("aria-expanded", String(open));
    }

    show(expanded || list.contains(active) || row.contains(active));
    button.addEventListener("click", () => {
      show(list.hidden);
      try {
        localStorage.setItem(key, button.getAttribute("aria-expanded"));
      } catch {
        // Keep folding available without storage.
      }
    });
    row.append(button);
    return button;
  }

  chapters.querySelectorAll("li.chapter-item:empty").forEach((item) => item.remove());

  // mdBook emits part titles and their chapters as siblings.
  for (const title of chapters.querySelectorAll(".part-title")) {
    const label = title.textContent;
    const list = document.createElement("ol");
    list.className = "section";
    while (title.nextElementSibling?.classList.contains("chapter-item")) {
      list.append(title.nextElementSibling);
    }
    title.replaceChildren();
    title.classList.add("expanded");
    addToggle(title, list, label, true).textContent = label;
    title.append(list);
  }

  for (const list of chapters.querySelectorAll(".chapter-item > .section")) {
    const row = list.previousElementSibling;
    const label = row.textContent;
    addToggle(row, list, label, false).setAttribute("aria-label", "Toggle " + label);
  }

  active?.scrollIntoView({ block: "nearest" });
})();
