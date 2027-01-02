// Draws the runners' SVG logos as the PNGs Pogue builds in (run by logos.sh, which has the arguments).
const { app, BrowserWindow } = require('electron')
const fs = require('fs')
const path = require('path')

const NAMES = ['wine', 'dosbox-x', 'waydroid', 'xenia', 'xbox', 'psx', 'ps2', 'ps3', 'dolphin', 'ppsspp', 'flycast',
               'melonds', 'retro', 'scummvm', 'ruffle', 'linux']
const SIZE = 256
const [runners, out] = process.argv.slice(-2)

function svgOf(name) {
  // (wine-pogue's folder may have its old name)
  const folders = name === 'wine' ? ['wine-pogue', 'wine-uwp'] : [`${name}-pogue`]
  const found = folders.map(f => path.join(runners, f, '.github', `${name}-pogue.svg`)).find(f => fs.existsSync(f))
  if (!found) throw new Error(`no logo of ${name}-pogue in ${runners}`)
  return fs.readFileSync(found).toString('base64')
}

app.disableHardwareAcceleration()
app.whenReady().then(async () => {
  const window = new BrowserWindow({ show: false })
  await window.loadURL('data:text/html,<meta charset=utf-8>')
  fs.mkdirSync(out, { recursive: true })
  for (const name of NAMES) {
    const png = await window.webContents.executeJavaScript(`new Promise((done, failed) => {
      const picture = new Image()
      picture.onload = () => {
        const canvas = document.createElement('canvas')
        canvas.width = canvas.height = ${SIZE}
        canvas.getContext('2d').drawImage(picture, 0, 0, ${SIZE}, ${SIZE})
        done(canvas.toDataURL('image/png'))
      }
      picture.onerror = () => failed(new Error('${name}: not drawn'))
      picture.src = 'data:image/svg+xml;base64,${svgOf(name)}'
    })`)
    fs.writeFileSync(path.join(out, `${name}.png`), Buffer.from(png.split(',')[1], 'base64'))
    console.log(`${name}.png`)
  }
  app.quit()
}).catch(e => { console.error(e.message); app.exit(1) })
