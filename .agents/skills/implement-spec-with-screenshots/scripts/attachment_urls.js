// Run in the PR page (chrome-devtools evaluate_script) while the description editor is open.
// Returns {"<file name without .png>": "https://github.com/user-attachments/assets/..."} for
// every image GitHub has inserted into the editor so far, in both forms GitHub uses:
// ![name](url) and <img ... alt="name" src="url" />.
() => {
  const box = [...document.querySelectorAll("textarea")].find((t) => t.value.includes("user-attachments/assets"));
  if (!box) return {};
  const urls = {};
  for (const m of box.value.matchAll(/!\[([^\]]*)\]\((https:\/\/github\.com\/user-attachments\/assets\/[^)\s]+)\)/g)) urls[m[1]] = m[2];
  for (const m of box.value.matchAll(/<img[^>]*?alt="([^"]*)"[^>]*?src="(https:\/\/github\.com\/user-attachments\/assets\/[^"]+)"/g)) urls[m[1]] = m[2];
  return urls;
}
