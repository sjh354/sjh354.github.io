const slug = (s) =>
  s
    .toLowerCase()
    .replace(/[^\p{L}\p{N}]+/gu, "-")
    .replace(/^-+|-+$/g, "");

function chip(text, onRemove) {
  const el = document.createElement("span");
  el.className = "chip";
  el.append(text);
  if (onRemove) {
    const x = document.createElement("button");
    x.type = "button";
    x.textContent = "×";
    x.setAttribute("aria-label", `Remove ${text}`);
    x.addEventListener("click", onRemove);
    el.append(x);
  }
  return el;
}

for (const root of document.querySelectorAll(".picker")) {
  const single = root.hasAttribute("data-single");
  const norm = root.hasAttribute("data-slug") ? slug : (s) => s.trim();
  const hidden = root.querySelector("input[type=hidden]");
  const form = hidden.form;
  const options = [...root.querySelectorAll(".picker-options li")].map((li) => li.textContent);
  let values = (single ? [hidden.value] : hidden.value.split(",")).map(norm).filter(Boolean);

  const box = document.createElement("div");
  box.className = "picker-box";
  const input = document.createElement("input");
  input.type = "text";
  input.className = "picker-input";
  input.autocomplete = "off";
  box.append(input);
  const menu = document.createElement("ul");
  menu.className = "picker-menu";
  menu.setAttribute("role", "listbox");
  menu.hidden = true;
  root.append(box, menu);

  let items = [];
  let active = 0;

  const render = () => {
    box.querySelectorAll(".chip").forEach((c) => c.remove());
    for (const v of values) {
      box.insertBefore(
        chip(v, () => {
          values = values.filter((x) => x !== v);
          change();
          input.focus();
        }),
        input,
      );
    }
  };
  const change = () => {
    hidden.value = values.join(", ");
    render();
    form.dispatchEvent(new Event("input"));
  };
  const close = () => (menu.hidden = true);
  const show = () => {
    const typed = norm(input.value);
    const query = typed.toLowerCase();
    items = options
      .filter((o) => !values.includes(o) && o.toLowerCase().includes(query))
      .map((value) => ({ value, create: false }));
    if (typed && !options.includes(typed) && !values.includes(typed)) {
      items.push({ value: typed, create: true });
    }
    active = Math.max(0, Math.min(active, items.length - 1));
    menu.replaceChildren(
      ...items.map((item, i) => {
        const li = document.createElement("li");
        li.setAttribute("role", "option");
        li.setAttribute("aria-selected", String(i === active));
        if (i === active) li.className = "active";
        if (item.create) {
          const label = document.createElement("span");
          label.className = "create";
          label.textContent = "Create ";
          li.append(label);
        }
        li.append(chip(item.value));
        li.addEventListener("mousedown", (e) => {
          e.preventDefault();
          pick(item.value);
        });
        li.addEventListener("mousemove", () => {
          if (active !== i) {
            active = i;
            show();
          }
        });
        return li;
      }),
    );
    menu.hidden = items.length === 0;
    menu.children[active]?.scrollIntoView({ block: "nearest" });
  };
  const pick = (v) => {
    values = single ? [v] : [...values, v];
    input.value = "";
    active = 0;
    change();
    if (single) close();
    else show();
  };

  box.addEventListener("mousedown", (e) => {
    if (e.target === box) {
      e.preventDefault();
      input.focus();
    }
  });
  input.addEventListener("focus", show);
  input.addEventListener("input", () => {
    active = 0;
    show();
  });
  input.addEventListener("blur", close);
  input.addEventListener("keydown", (e) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      if (menu.hidden) return show();
      active = (active + (e.key === "ArrowDown" ? 1 : items.length - 1)) % items.length;
      show();
    } else if (e.key === "Enter" || (e.key === "," && !single)) {
      e.preventDefault();
      if (!menu.hidden && items[active]) pick(items[active].value);
    } else if (e.key === "Backspace" && !input.value && values.length) {
      values = values.slice(0, -1);
      change();
      show();
    } else if (e.key === "Escape") {
      close();
    }
  });
  form.addEventListener("submit", () => {
    const typed = norm(input.value);
    if (typed && !values.includes(typed)) {
      values = single ? [typed] : [...values, typed];
      hidden.value = values.join(", ");
    }
  });

  render();
}
