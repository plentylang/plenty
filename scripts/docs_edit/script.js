(() => {
    const { token, source, revision } = JSON.parse(document.currentScript.dataset.editor);
    const endpoint = "/__docs_edit";
    const headers = { "X-Docs-Edit-Token": token };
    const dialog = document.createElement("dialog");
    dialog.className = "docs-edit-dialog";
    dialog.innerHTML = `
        <form>
            <label for="docs-edit-prompt">What should change?</label>
            <blockquote></blockquote>
            <textarea id="docs-edit-prompt" rows="5" required autofocus></textarea>
            <p role="alert" hidden></p>
            <footer>
                <button type="button">Cancel</button>
                <button type="submit">Send to Codex</button>
            </footer>
        </form>`;
    const form = dialog.querySelector("form");
    const quote = dialog.querySelector("blockquote");
    const prompt = dialog.querySelector("textarea");
    const error = dialog.querySelector("[role=alert]");
    const cancel = dialog.querySelector("button[type=button]");
    const submit = dialog.querySelector("button[type=submit]");
    const status = document.createElement("output");
    status.className = "docs-edit-status";
    status.hidden = true;
    document.body.append(dialog, status);

    let selected;
    let section = "";
    let position = 0;
    for (const element of document.querySelectorAll("main :is(h1, h2, h3, h4, h5, h6, p)")) {
        if (element.tagName !== "P") {
            section = element.textContent.trim();
            continue;
        }
        const paragraph = element.textContent.trim();
        if (!paragraph) continue;
        const context = { page: location.pathname, source, section, paragraph, position: String(++position) };
        const button = document.createElement("button");
        button.className = "docs-edit-button";
        button.type = "button";
        button.textContent = "Edit";
        button.setAttribute("aria-label", `Ask Codex to edit paragraph ${position}`);
        element.classList.add("docs-edit-paragraph");
        element.append(button);
        button.addEventListener("click", () => {
            selected = context;
            quote.textContent = paragraph;
            error.hidden = true;
            form.reset();
            dialog.showModal();
        });
    }

    function showStatus({ pending, result }) {
        status.hidden = !pending && !result;
        const progress = pending ? `Codex editing · ${pending} in progress or queued` : "";
        status.textContent = [progress, result].filter(Boolean).join("\n");
    }

    cancel.addEventListener("click", () => dialog.close());
    dialog.addEventListener("cancel", (event) => {
        if (submit.disabled) event.preventDefault();
    });

    form.addEventListener("submit", async (event) => {
        event.preventDefault();
        if (!prompt.value.trim() || submit.disabled) return;
        submit.disabled = true;
        cancel.disabled = true;
        error.hidden = true;
        try {
            const response = await fetch(endpoint, {
                method: "POST",
                headers: { ...headers, "Content-Type": "application/json" },
                body: JSON.stringify({ ...selected, prompt: prompt.value.trim() }),
            });
            const data = await response.json();
            if (!response.ok) throw new Error(data.error);
            showStatus(data);
            dialog.close();
        } catch (failure) {
            error.textContent = failure.message || "Could not reach the local docs editor.";
            error.hidden = false;
        } finally {
            submit.disabled = false;
            cancel.disabled = false;
        }
    });

    async function refresh() {
        try {
            const response = await fetch(`${endpoint}/status`, {
                headers: { ...headers, "X-Docs-Edit-Page": location.pathname },
            });
            if (response.status === 403 && !dialog.open) {
                location.reload();
                return;
            }
            if (!response.ok) return;
            const data = await response.json();
            showStatus(data);
            if (data.revision && data.revision !== revision && !dialog.open) {
                location.reload();
                return;
            }
        } catch {
            // The preview may be restarting. Retry without disturbing an open draft.
        } finally {
            setTimeout(refresh, 1200);
        }
    }
    refresh();
})();
