// The chat page: phoenix.js for the connection, plain DOM for the rest. The
// browser sends the session cookie with the connection. Text from others is
// only ever added as text, never as HTML.
(() => {
  const chat = document.getElementById("chat");
  if (!chat) return;
  const byId = (id) => document.getElementById(id);
  const status = byId("status");
  const field = byId("send").elements.text;

  const socket = new Phoenix.Socket("/socket");
  socket.onError(() => { status.textContent = "Reconnecting"; });
  socket.connect();
  const room = socket.channel("room:lobby");

  let typing;
  room.on("said", ({ from, text }) => {
    byId("typing").textContent = "";
    // The name has its own element, or one like "Ada: hi" would pass for a message.
    const name = document.createElement("b");
    name.textContent = from;
    byId("messages").append(item(name, " ", text));
  });
  room.on("typing", ({ from }) => {
    byId("typing").textContent = `${from} is typing`;
    clearTimeout(typing);
    typing = setTimeout(() => { byId("typing").textContent = ""; }, 3000);
  });
  // Follows who is in the room. A visitor has one meta for each open tab.
  const presence = new Phoenix.Presence(room);
  presence.onSync(() => {
    const names = presence.list((name, { metas }) => metas.length > 1 ? `${name} (${metas.length} tabs)` : name);
    byId("people").replaceChildren(...names.sort().map((name) => item(name)));
  });
  room.onError(() => { status.textContent = "Reconnecting"; });
  room.join()
    .receive("ok", ({ name }) => { byId("name").textContent = name; status.textContent = "Connected"; })
    .receive("error", ({ reason }) => {
      // Otherwise the socket would connect, and be refused, again and again.
      socket.disconnect();
      // This visitor logged out in another tab, or the session has expired.
      if (reason === "unauthorized") location.replace("/");
      else status.textContent = `Refused: ${reason}`;
    });

  let told = 0;
  field.addEventListener("input", () => {
    if (Date.now() - told > 2000) { told = Date.now(); room.push("typing", {}); }
  });
  byId("send").addEventListener("submit", (event) => {
    event.preventDefault();
    const text = field.value;
    room.push("say", { text })
      .receive("ok", () => { if (field.value === text) field.value = ""; status.textContent = "Connected"; })
      .receive("error", ({ reason }) => { status.textContent = reason; })
      .receive("timeout", () => { status.textContent = "Not sent"; });
  });

  byId("leave").addEventListener("submit", async (event) => {
    event.preventDefault();
    // A logout is answered with a redirect. The server answers 503, and leaves
    // the cookie, if it is too busy to close this visitor's other tabs.
    const answer = await fetch("/logout", { method: "POST", redirect: "manual" }).catch(() => null);
    if (answer?.type === "opaqueredirect") location.replace("/");
    else status.textContent = "Still logged in. Try again.";
  });

  function item(...content) {
    const li = document.createElement("li");
    li.append(...content);
    return li;
  }
})();
