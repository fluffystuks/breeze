'use strict'
const $ = id => document.getElementById(id)
const picker = $('picker'), editor = $('editor'), settings = $('settings')
const wide = matchMedia('(min-width:960px)')
const token = location.hash.slice(1) || sessionStorage.getItem('session')
if (token) sessionStorage.setItem('session', token)
history.replaceState(null, '', '/')
let state, groups = [], nodes = new Map(), active, busy = false, lines = [], editing
let timer, browsing = false
const icons = new Map([["Telegram", "M2 11 22 3l-4 18-7-5 7-9-10 8Z"], ["Discord", "M5 5Q12 2 19 5L22 17 17 20 15 18Q12 19 9 18L7 20 2 17ZM7 12a2 2 0 1 0 4 0 2 2 0 1 0-4 0M13 12a2 2 0 1 0 4 0 2 2 0 1 0-4 0"], ["YouTube", "M2 5Q12 3 22 5Q24 12 22 19Q12 21 2 19Q0 12 2 5M10 8v8l6-4Z"], ["AI", "M12 1Q13 11 23 12Q13 13 12 23Q11 13 1 12Q11 11 12 1"], ["Российские сайты", "M2 6H22V9H2ZM2 11H22V14H2ZM2 16H22V19H2Z"], ["Игры", "M6 5H18Q21 5 23 19H19L15 15H9L5 19H1Q3 5 6 5M5 9V11H7V13H9V11H11V9H9V7H7V9ZM15 10h2V8h-2ZM18 13h2v-2h-2Z"], ["Торрент", "M10 3H14V12H19L12 19 5 12H10ZM3 20H21V22H3Z"]])
function routeIcon(el,name) {
  const shape = icons.get(name.replace(/^[^a-zа-я]+/i,'')) || 'M3 5H21V8H3ZM3 11H17V14H3ZM3 17H12V20H3Z'
  const svg=document.createElementNS('http://www.w3.org/2000/svg','svg')
  const path=document.createElementNS(svg.namespaceURI,'path')
  svg.setAttribute('viewBox','0 0 24 24')
  svg.setAttribute('aria-hidden','true')
  path.setAttribute('fill','currentColor')
  path.setAttribute('fill-rule','evenodd')
  path.setAttribute('d',shape)
  svg.append(path)
  el.prepend(svg)
}
const favorites = new Set(JSON.parse(sessionStorage.getItem('favorites') || '[]'))
const modes = ['rule', 'global', 'direct']

async function request(op, params = {}) {
  const response = await fetch('/panel', {
    method:'POST', headers:{'X-Breeze-Session':token, 'Content-Type':'application/json'},
    body:JSON.stringify({op,...params})
  }).catch(() => { throw Error('Панель недоступна. Откройте её заново через vpn ui.') })
  if (response.status === 403) throw Error('Откройте новую сессию через vpn ui.')
  const result = await response.json()
  if (!response.ok) throw Error(result.error)
  return result
}
function note(message) {
  $('toast').textContent = message
  $('toast').hidden = false
  clearTimeout(timer)
  timer = setTimeout(() => $('toast').hidden = true, 2800)
}
async function run(work) {
  if (busy) return
  busy = true
  try { await work() }
  catch (error) {
    const out = editor.open ? $('explain') : settings.open ? $('hint') : picker.open ? $('result') : $('notice')
    out.textContent = error.message
    out.classList.add('error')
  } finally { busy = false }
}
function add(parent, tag, cls, text) {
  const el = document.createElement(tag)
  el.className = cls
  if (text != null) el.textContent = text
  parent.append(el)
  return el
}
function button(parent, cls, text, click) {
  const el = add(parent,'button',cls,text)
  el.onclick = click
  return el
}
function label(name) {
  if (name === 'DIRECT') return 'Напрямую'
  if (name === 'REJECT') return 'Блокировать'
  return name || 'Не выбрано'
}
function endpoint(name) {
  const seen = new Set()
  while (nodes.get(name)?.now && !seen.has(name)) {
    seen.add(name)
    name = nodes.get(name).now
  }
  return name
}
const ping = name => nodes.get(name)?.ping > 0 ? nodes.get(name).ping+' мс' : '—'
const special = name => nodes.get(name)?.all || ['DIRECT','REJECT','PASS','REJECT-DROP'].includes(name)
const allowed = group => (group.all || []).filter(name => !special(name))
function clearMessage(el, text='') {
  el.classList.remove('error')
  el.textContent = text
}
async function refresh(preferred = active?.name) {
  const next = await request('state')
  state = next
  nodes = new Map(next.nodes.map(n => [n.name,n]))
  groups = next.nodes.filter(n => n.type === 'Selector' && Array.isArray(n.all))
  groups.sort((a,b) => Number(b.name === state.group) - Number(a.name === state.group))
  if (state.mode === 'global') groups = groups.filter(g => g.name === 'GLOBAL')
  else if (groups.length > 1) groups = groups.filter(g => g.name !== 'GLOBAL')
  active = groups.find(g => g.name === preferred) || groups[0]
  $('profile').textContent = next.preset
  $('mode').selectedIndex = modes.indexOf(state.mode)
  $('add').disabled = false
  const selectable=groups.filter(g=>allowed(g).length)
  $('nodes').disabled = !selectable.length || state.mode==='direct'
  $('groupSelect').replaceChildren(...selectable.map(g=>new Option(g.name,g.name)))
  if(browsing && $('nodes').disabled) setBrowser(false)
  clearMessage($('notice'),state.mode === 'direct' ? 'Режим «Напрямую». Правила приостановлены.' :
    state.mode === 'global' ? 'Используется группа GLOBAL. Правила приостановлены.' :
    groups.length ? '' : 'В этом профиле нет групп с ручным выбором.')
  drawGroups()
  drawRules()
  if (picker.open || wide.matches) showGroup(false)
}
function drawGroups() {
  $('banner').replaceChildren()
  $('services').replaceChildren()
  groups.forEach((g,i) => {
    const row = i ? add($('services'),'div','service') : $('banner')
    row.classList.toggle('focused', g === active && picker.open)
    const el = button(row,'','',() => {
      if (busy) return
      active = g
      showGroup(true)
    })
    el.disabled = state.mode === 'direct'
    el.setAttribute('aria-current',String(row.classList.contains('focused')))
    const target = endpoint(g.now)
    routeIcon(add(el,'span','routeName',g.name),g.name)
    add(el,'span',g.now==='DIRECT'?'bypass':'path',label(g.now))
    add(el,'span','outlet',target==='DIRECT'?'Без VPN':label(target))
    add(el,'span','latency',ping(target))
    add(el,'span','chevron','›')
  })
}
function showGroup(reset) {
  if (!active || state.mode === 'direct' || editor.open) {
    picker.close()
    return
  }
  if (picker.open && picker.classList.contains('docked') !== wide.matches) picker.close()
  picker.classList.toggle('docked',wide.matches)
  if (!picker.open) wide.matches || browsing ? picker.show() : picker.showModal()
  drawGroups()
  const g = active
  $('groupSelect').value=g.name
  $('forGroup').textContent = 'Куда направлять трафик группы «'+g.name+'»?'
  $('routeStatus').textContent = 'Сейчас: '+[...new Set([g.now,endpoint(g.now)])].map(label).join(' → ')
  const linked = groups.filter(other => other.now === g.name)
  $('scope').textContent = linked.length ? 'Выбор затронет и связанные группы: '+linked.map(n=>n.name).join(', ')+'.' :
    'Выбор применяется сразу для новых соединений.'
  const pinned = $('pinned')
  pinned.replaceChildren()
  for (const name of g.all.filter(special)) {
    const el = button(pinned,'',(g.now===name?'✓ ':'')+label(name),()=>select(g,name))
    el.setAttribute('aria-pressed',String(g.now===name))
    const target = endpoint(name)
    if (target !== name) add(el,'small','',label(target))
  }
  const hasNodes = allowed(g).length > 0
  $('browser').hidden = $('manualChoice').hidden = !hasNodes
  $('manualChoice').textContent = pinned.childElementCount ? 'Или выберите конкретный сервер' : 'Выберите сервер'
  clearMessage($('result'))
  if (!hasNodes) {
    $('grid').replaceChildren()
    $('result').textContent='Этот профиль ограничивает выбор маршрутами выше.'
    for (const other of groups.filter(other=>other!==g && g.all.includes(other.name))) {
      button($('result'),'','Настроить группу «'+other.name+'» →',()=>{
        if (!busy) { active=other; showGroup(true) }
      })
    }
    return
  }
  if (reset) {
    $('findNode').value=''
    $('onlyFav').checked=false
  }
  renderNodes(reset)
}
function renderNodes(reset=true) {
  const g=active
  if (!g) return
  const grid=$('grid'), scroll=grid.scrollTop
  const terms=$('findNode').value.toLowerCase().trim().split(/\s+/)
  const all=allowed(g)
  const items=all.filter(n=>(!$('onlyFav').checked||favorites.has(n)) &&
    terms.every(t=>(n+' '+(nodes.get(n)?.type||'')).toLowerCase().includes(t)))
  const delay=n=>nodes.get(n)?.ping||Infinity
  items.sort((a,b)=>Number(b===g.now)-Number(a===g.now)||delay(a)-delay(b))
  $('matches').textContent='Серверы · '+items.length
  $('pingAll').textContent='Пинг всей группы'
  grid.replaceChildren()
  for (const name of items) {
    const row=add(grid,'div','node')
    const star=button(row,'favorite'+(favorites.has(name)?' saved':''),favorites.has(name)?'★':'☆',()=>{
      if (favorites.has(name)) favorites.delete(name)
      else favorites.add(name)
      sessionStorage.setItem('favorites',JSON.stringify([...favorites]))
      renderNodes(false)
    })
    star.setAttribute('aria-label','Избранное · '+name)
    star.setAttribute('aria-pressed',String(favorites.has(name)))
    const el=button(row,'selectNode',(name===g.now?'✓ ':'')+name,()=>select(g,name))
    el.setAttribute('aria-pressed',String(name===g.now))
    if ($('protocol').checked) add(el,'small','',nodes.get(name)?.type)
    const probe=button(row,'probe',ping(name)+' ↻',()=>measure(probe,name))
    probe.title='Проверить пинг · '+name
  }
  if(!items.length) grid.textContent='Серверов по этому фильтру нет.'
  grid.scrollTop=reset?0:scroll
}
function select(g,name) {
  if (name===g.now) return
  run(async()=>{
    clearMessage($('result'),'Меняем маршрут…')
    await request('select',{group:g.name,name})
    await refresh(g.name)
    if(active?.name!==g.name || active.now!==name) throw Error('Ядро не подтвердило выбор. Проверьте маршрут.')
    if(!wide.matches&&!browsing) picker.close()
    document.querySelector('.focused button')?.classList.add('updated')
    note(g.name+' → '+label(name))
  })
}
function measure(trigger,name) {
  const g=active
  run(async()=>{
    trigger.setAttribute('aria-busy','true')
    document.body.classList.toggle('measuring',!name)
    clearMessage($('result'),name?'Проверяем '+name+'…':'Проверяем всю группу, включая скрытые серверы…')
    try {
      const result=await request(name?'ping':'batch',{group:g.name,name})
      const checked=name?[name]:allowed(g)
      let count=0
      for(const n of checked) {
        const value=name?result:result[n]
        if(nodes.has(n)) nodes.get(n).ping=value||null
        if(value>0) count++
      }
      drawGroups()
      if(name) {
        trigger.textContent=ping(name)+' ↻'
        trigger.classList.add('fresh')
      } else renderNodes()
      $('result').textContent=name?name+' — '+(result?result+' мс':'нет ответа'):'Ответили '+count+' из '+checked.length
    } finally {
      trigger.removeAttribute('aria-busy')
      document.body.classList.remove('measuring')
    }
  })
}

const kinds=['DOMAIN-SUFFIX','DOMAIN','IP-CIDR','PROCESS-NAME']
function drawRules() {
  const box=$('custom')
  box.replaceChildren()
  lines=state.rules.split(/\r?\n/)
  const entries=lines.map((s,i)=>({text:s.trim().replace(/^-\s+/,''),i}))
    .filter(r=>r.text && !r.text.startsWith('#'))
  if(!entries.length) add(box,'p','','Добавьте правило для сайта, сети или приложения.')
  entries.forEach(({text,i},order)=>{
    const row=add(box,'div','rule')
    const edit=button(row,'edit',text,()=>openEditor(i))
    const [kind,value,target,...flags]=text.split(',')
    if(kinds.includes(kind)&&target&&!flags.some(f=>f!=='no-resolve')) {
      edit.textContent=value
      add(edit,'small','',$('type').options[kinds.indexOf(kind)].text+' → '+label(target))
    }
    for(const d of [-1,1]) {
      const neighbor=entries[order+d]
      const arrow=button(row,'',d<0?'↑':'↓',()=>{
        const next=lines.slice()
        next[i]=lines[neighbor.i]
        next[neighbor.i]=lines[i]
        saveRules(next)
      })
      arrow.disabled=!neighbor
      arrow.setAttribute('aria-label',d<0?'Выше':'Ниже')
    }
    button(row,'','Изменить',()=>openEditor(i))
  })
}
function showFields() {
  const raw=$('type').selectedIndex===4
  $('targetRow').hidden=$('targetSearch').hidden=raw
  $('value').placeholder=['example.org','mail.example.org','192.0.2.0/24','Telegram.exe','DOMAIN,example.org,DIRECT'][$('type').selectedIndex]
  clearMessage($('explain'),(editing<0?'Новое правило встанет первым. ':'')+
    'При сохранении клиент обновит подписку и проверит профиль. Соединения могут прерваться.')
}
function openEditor(i) {
  if(busy) return
  picker.close()
  editing=i
  const raw=i<0?'':lines[i].trim().replace(/^-\s+/,'')
  const [kind,value,target,...flags]=raw.split(',')
  const type=kinds.indexOf(kind)
  const simple=type>=0 && target && (type===2 ? flags.join(',')==='no-resolve' : !flags.length)
  $('type').selectedIndex=i<0?0:simple?type:4
  $('value').value=simple?value:raw
  const select=$('target')
  $('targetSearch').value=''
  select.replaceChildren()
  const names=new Set([state.group,'DIRECT','REJECT',...groups.map(g=>g.name),...nodes.keys()])
  if(simple) names.add(target)
  for(const name of names) if(name) select.add(new Option(label(name),name))
  if(simple) select.value=target
  $('targetSearch').oninput=()=>{
    const q=$('targetSearch').value.trim().toLowerCase()
    const options=[...names].filter(n=>n&&(label(n)+' '+n).toLowerCase().includes(q))
    const previous=select.value
    select.replaceChildren(...options.map(n=>new Option(label(n),n)))
    if(options.includes(previous)) select.value=previous
  }
  $('heading').textContent=i<0?'Новое правило':'Изменить правило'
  $('remove').hidden=i<0
  showFields()
  editor.showModal()
  $('value').focus()
}
function saveRules(next) {
  run(async()=>{
    const after=next.join(state.rules.includes('\r\n')?'\r\n':'\n')
    $('save').disabled=true
    $('remove').disabled=true
    clearMessage(editor.open?$('explain'):$('notice'),'Проверяем профиль…')
    try {
      await request('rules',{before:state.rules,after})
      state.rules=after
      drawRules()
      editor.close()
      note('Правила сохранены')
      await refresh()
    } finally {
      $('save').disabled=false
      $('remove').disabled=false
    }
  })
}
$('form').onsubmit=e=>{
  e.preventDefault()
  const i=$('type').selectedIndex
  const target=$('target').value
  let value=$('value').value.trim()
  const fail=()=>clearMessage($('explain'),'Проверьте значение. Пример — '+$('value').placeholder)
  if(!value) return fail()
  if(i<4) {
    if(i<2) {
      try {
        value=new URL(/^https?:\/\//i.test(value)?value:'https://'+value).hostname.replace(/\.$/,'')
        if(!/^[a-z0-9-]+(\.[a-z0-9-]+)+$/i.test(value)||/^[\d.]+$/.test(value))return fail()
      } catch {return fail()}
    }
    if(i===2) {
      if(!/^\d{1,3}(\.\d{1,3}){3}(\/\d{1,2})?$/.test(value)||value.split('/')[0].split('.').some(n=>+n>255)||+value.split('/')[1]>32)return fail()
      if(!value.includes('/'))value+='/32'
    }
    if(!target||/[,#;\r\n]/.test(value+target))return fail()
    value=[kinds[i],value,target].join(',')+(i===2?',no-resolve':'')
  }
  const next=lines.slice()
  if(editing<0)next.unshift(value)
  else next[editing]=value
  saveRules(next)
}
$('remove').onclick=()=>{
  if(confirm('Удалить правило «'+lines[editing]+'»?')) saveRules(lines.filter((_,i)=>i!==editing))
}
$('type').onchange=showFields
$('add').onclick=()=>openEditor(-1)
$('cancel').onclick=()=>{if(!busy)editor.close()}
editor.oncancel=e=>{if(busy)e.preventDefault()}
editor.onclose=()=>{if(wide.matches&&!busy)showGroup(false)}
$('findNode').oninput=$('onlyFav').onchange=()=>renderNodes()
$('pingAll').onclick=()=>measure($('pingAll'))
picker.onclose=()=>{if(!picker.open)drawGroups()}
wide.onchange=()=>{if(active&&!editor.open&&!browsing){picker.close();if(wide.matches)showGroup(false)}}
$('refresh').onclick=()=>run(()=>refresh())
function setBrowser(value) {
  browsing=value
  $('policy').hidden=value
  $('switchGroup').hidden=!value
  $('routes').setAttribute('aria-pressed',String(!value))
  $('nodes').setAttribute('aria-pressed',String(value))
  document.body.classList.toggle('catalogue',value)
}
$('groupSelect').onchange=()=>{
  if(busy){$('groupSelect').value=active.name;return}
  active=groups.find(g=>g.name===$('groupSelect').value)
  showGroup(true)
}
$('routes').onclick=()=>{
  setBrowser(false)
  if(!wide.matches)picker.close()
  else if(active)showGroup(false)
}
$('back').onclick=()=>{if(browsing)$('routes').click();else picker.close()}
$('nodes').onclick=()=>{
  if(busy||!state)return
  const g=groups.find(n=>allowed(n).length)
  if(!g||state.mode==='direct')return note('Нет доступных серверов в этом режиме')
  setBrowser(true)
  if(!allowed(active).length)active=g
  showGroup(true)
  $('findNode').focus()
}
$('options').onclick=()=>settings.showModal()
$('close').onclick=()=>settings.close()
$('theme').onchange=()=>document.documentElement.dataset.theme=$('theme').value
$('protocol').onchange=()=>renderNodes(false)
$('advanced').onclick=()=>run(()=>request('legacy'))
$('mode').onchange=()=>{
  const mode=modes[$('mode').selectedIndex]
  $('mode').selectedIndex=modes.indexOf(state?.mode)
  if(!state)return
  run(async()=>{
    await request('mode',{mode})
    await refresh()
    clearMessage($('hint'),'Режим изменён')
  })
}
$('routes').setAttribute('aria-pressed','true')
$('nodes').disabled=true
clearMessage($('notice'),'Загружаем маршруты…')
run(()=>refresh())
setInterval(()=>{if(!busy)request('keep').catch(()=>clearMessage($('notice'),'Сеанс завершён. Откройте vpn ui заново.'))},60000)
