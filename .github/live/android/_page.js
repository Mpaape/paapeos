// What a page of the client's or of a service shows, and where: every text,
// field and button that is in sight, in the telephone's own pixels from the
// page's corner. The service's bar is added by the client outside the body.
// _phone.py has the page answer this. A button that something covers, that is
// scrolled away or that has no name is not told, or told without one. Until the
// page is painted, what is on the screen is the one before it.
(() => {
  if (!performance.getEntriesByName("first-contentful-paint").length) return "[]";
  const words = (element) => {
    let said = "";
    for (const child of element.childNodes) {
      if (child.nodeType === Node.TEXT_NODE) {
        said += child.data;
      } else if (child.nodeType === Node.ELEMENT_NODE && child.ariaHidden !== "true" && child.checkVisibility()) {
        said += ` ${words(child)} `;
      }
    }
    return said.replace(/\s+/g, " ").trim();
  };
  const view = visualViewport;
  const pixels = view.scale * devicePixelRatio;
  const told = [];
  for (const element of document.querySelectorAll("body *, #paapeos-service-bar, #paapeos-service-bar *")) {
    const field = element.matches("textarea, input:not([type=hidden], [type=checkbox], [type=radio], [type=range])");
    const button = element.matches("button, summary, a[href], [role=button], [role=tab]");
    const text = [...element.childNodes].some((child) => child.nodeType === Node.TEXT_NODE && child.data.trim());
    if (!(field || button || text || element.ariaLabel)) continue;
    // The field of six digits is transparent, over the places that show them.
    const drawn = field && element.closest(".digits.drawn");
    if (element.closest("[inert]") || !element.checkVisibility({ opacityProperty: !drawn, visibilityProperty: true })) continue;

    const whole = element.getBoundingClientRect();
    let left = Math.max(whole.left, view.offsetLeft);
    let top = Math.max(whole.top, view.offsetTop);
    let right = Math.min(whole.right, view.offsetLeft + view.width);
    let bottom = Math.min(whole.bottom, view.offsetTop + view.height);
    for (let around = element.parentElement; around && around !== document.body; around = around.parentElement) {
      if (getComputedStyle(around).overflow === "visible") continue;
      const edge = around.getBoundingClientRect();
      left = Math.max(left, edge.left);
      top = Math.max(top, edge.top);
      right = Math.min(right, edge.right);
      bottom = Math.min(bottom, edge.bottom);
    }
    if (right - left < 1 || bottom - top < 1) continue;

    const touched = document.elementFromPoint((left + right) / 2, (top + bottom) / 2);
    const free =
      touched &&
      (element.contains(touched) ||
        touched.closest("label")?.control === element ||
        (!field && !button && (touched.contains(element) || getComputedStyle(element).pointerEvents === "none")));
    if (!free) continue;

    const secret = element.type === "password";
    told.push({
      kind: field ? "EditText" : button ? "Button" : "TextView",
      text: field ? (secret ? "•".repeat(element.value.length) : element.value) : words(element),
      name: element.ariaLabel || element.labels?.[0]?.textContent.trim() || "",
      id: element.id,
      package: "org.paapeos.android",
      password: secret,
      cut: whole.right - whole.left - (right - left) > 1 || whole.bottom - whole.top - (bottom - top) > 1,
      box: [left - view.offsetLeft, top - view.offsetTop, right - view.offsetLeft, bottom - view.offsetTop].map((at) =>
        Math.round(at * pixels),
      ),
    });
  }
  return JSON.stringify(told);
})();
