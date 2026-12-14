import { Crepe } from '@milkdown/crepe'

const out = document.getElementById('out')
const posts = await (await fetch('posts.json')).json()
const results = []
for (const p of posts) {
  const root = document.createElement('div')
  document.body.append(root)
  const crepe = new Crepe({ root, defaultValue: p.md })
  await crepe.create()
  results.push({ name: p.name, md: crepe.getMarkdown() })
  await crepe.destroy()
  root.remove()
}
out.textContent = JSON.stringify(results)
