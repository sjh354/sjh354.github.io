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

function element(tag, className) {
  const el = document.createElement(tag);
  if (className) el.className = className;
  return el;
}

function menu(input, { norm, options, hide, selected, pick }) {
  const list = element("ul", "picker-menu");
  list.setAttribute("role", "listbox");
  let items = [];
  let active = 0;
  const show = () => {
    const typed = norm(input.value);
    const query = typed.toLowerCase();
    items = options
      .filter((o) => !hide(o) && o.toLowerCase().includes(query))
      .map((value) => ({ value, create: false }));
    if (typed && !options.includes(typed) && !hide(typed)) {
      items.push({ value: typed, create: true });
    }
    active = Math.max(0, Math.min(active, items.length - 1));
    list.replaceChildren(
      ...items.map((item, i) => {
        const li = element("li", i === active ? "active" : "");
        li.setAttribute("role", "option");
        li.setAttribute("aria-selected", String(selected(item.value)));
        if (item.create) li.append(Object.assign(element("span", "create"), { textContent: "Create " }));
        li.append(chip(item.value));
        if (selected(item.value)) li.append(Object.assign(element("span", "check"), { textContent: "✓" }));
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
    list.hidden = items.length === 0;
    list.children[active]?.scrollIntoView({ block: "nearest" });
  };
  input.addEventListener("input", () => {
    active = 0;
    show();
  });
  const keys = (e, close) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      if (!items.length) return;
      active = (active + (e.key === "ArrowDown" ? 1 : items.length - 1)) % items.length;
      show();
    } else if (e.key === "Enter") {
      e.preventDefault();
      if (items[active]) pick(items[active].value);
    } else if (e.key === "Escape") {
      e.preventDefault();
      close();
    }
  };
  return { list, show, keys, reset: () => (active = 0) };
}

function single(root, hidden, options) {
  const form = hidden.form;
  let value = hidden.value.trim();
  const button = element("button", "select-btn");
  button.type = "button";
  const label = element("span", "select-value");
  button.append(label, Object.assign(element("span", "caret"), { textContent: "▾" }));
  const pop = element("div", "select-pop");
  pop.hidden = true;
  const input = element("input", "picker-input");
  input.type = "text";
  input.autocomplete = "off";
  const m = menu(input, {
    norm: (s) => s.trim(),
    options,
    hide: () => false,
    selected: (v) => v === value,
    pick: (v) => {
      value = v;
      hidden.value = v;
      label.textContent = v;
      form.dispatchEvent(new Event("input"));
      close();
      button.focus();
    },
  });
  pop.append(input, m.list);
  root.append(button, pop);
  label.textContent = value;

  const open = () => {
    pop.hidden = false;
    input.value = "";
    m.reset();
    m.show();
    input.focus();
  };
  const close = () => (pop.hidden = true);
  button.addEventListener("click", () => (pop.hidden ? open() : close()));
  button.addEventListener("keydown", (e) => {
    if (e.key === "ArrowDown" || e.key === "Enter") {
      e.preventDefault();
      open();
    }
  });
  input.addEventListener("keydown", (e) =>
    m.keys(e, () => {
      close();
      button.focus();
    }),
  );
  input.addEventListener("blur", (e) => {
    if (!root.contains(e.relatedTarget)) close();
  });
  form.addEventListener("submit", () => {
    const typed = input.value.trim();
    if (!pop.hidden && typed) hidden.value = typed;
  });
}

function multi(root, hidden, options) {
  const form = hidden.form;
  let values = hidden.value.split(",").map(slug).filter(Boolean);
  const box = element("div", "picker-box");
  const input = element("input", "picker-input");
  input.type = "text";
  input.autocomplete = "off";
  box.append(input);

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
  const pick = (v) => {
    values = [...values, v];
    input.value = "";
    m.reset();
    change();
    m.show();
  };
  const m = menu(input, {
    norm: slug,
    options,
    hide: (v) => values.includes(v),
    selected: () => false,
    pick,
  });
  m.list.hidden = true;
  root.append(box, m.list);

  box.addEventListener("mousedown", (e) => {
    if (e.target === box) {
      e.preventDefault();
      input.focus();
    }
  });
  input.addEventListener("focus", m.show);
  input.addEventListener("blur", () => (m.list.hidden = true));
  input.addEventListener("keydown", (e) => {
    if (e.key === ",") {
      e.preventDefault();
      const typed = slug(input.value);
      if (typed && !values.includes(typed)) pick(typed);
    } else if (e.key === "Backspace" && !input.value && values.length) {
      values = values.slice(0, -1);
      change();
      m.show();
    } else {
      m.keys(e, () => (m.list.hidden = true));
    }
  });
  form.addEventListener("submit", () => {
    const typed = slug(input.value);
    if (typed && !values.includes(typed)) {
      values = [...values, typed];
      hidden.value = values.join(", ");
    }
  });
  render();
}

for (const root of document.querySelectorAll(".picker")) {
  const hidden = root.querySelector("input[type=hidden]");
  const options = [...root.querySelectorAll(".picker-options li")].map((li) => li.textContent);
  if (root.hasAttribute("data-single")) single(root, hidden, options);
  else multi(root, hidden, options);
}
