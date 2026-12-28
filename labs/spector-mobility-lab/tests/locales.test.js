import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {runInNewContext} from 'node:vm';
import {ru,languageKey,languages,validLanguage,initialLanguage,rememberLanguage,numberLocale,dateLocale,displayLabel,displayZone,apiMessage} from '../src/locales.js';
import {labelsEN,labelsAR} from '../src/studio.js';
import {twinEN,twinAR} from '../src/twin.js';
import {experimentEN,experimentAR} from '../src/experiment.js';
import {perfEN,perfAR} from '../src/performance.js';
import {evidenceEN,evidenceAR} from '../src/evidence.js';
const source=readFileSync(new URL('../src/app.js',import.meta.url),'utf8');
const html=readFileSync(new URL('../index.html',import.meta.url),'utf8');
test('all effective English and Arabic dictionary keys and value types are covered in Russian',()=>{
  const begin=source.indexOf('const en={'),end=source.indexOf('const dictionaries=');
  assert.ok(begin>=0&&end>begin);
  const {en,ar}=runInNewContext(source.slice(begin,end)+'\n;({en,ar})',{
    labelsEN,labelsAR,twinEN,twinAR,experimentEN,experimentAR,perfEN,perfAR,evidenceEN,evidenceAR
  });
  assert.deepEqual(Object.keys(ru).sort(),Object.keys(en).sort());
  assert.deepEqual(Object.keys(ar).sort(),Object.keys(en).sort());
  for(const [k,v] of Object.entries(en)){
    assert.ok(ru[k],k);
    if(Array.isArray(v)){
      assert.ok(Array.isArray(ru[k]),k);assert.equal(ru[k].length,v.length,k);
    }else assert.equal(typeof ru[k],'string',k);
  }
  for(const m of html.matchAll(/\bdata-i="([^"]+)"/g))assert.ok(ru[m[1]],m[1]);
  assert.match(ru.evScope,/синтетический спрос/);
  assert.match(ru.pfScope,/не измерение одновременных пользователей/);
  assert.match(ru.econNotice,/не фактическая операционная прибыль/);
});
test('language preference persists independently from tokens, with compatible default and denied storage',()=>{
  const store=new Map();
  const storage={getItem:k=>store.get(k),setItem:(k,v)=>store.set(k,v)};
  assert.equal(initialLanguage(storage),'en');
  assert.deepEqual(languages,['en','ar','ru']);
  for(const lang of languages){
    assert.ok(validLanguage(lang));rememberLanguage(lang,storage);assert.equal(initialLanguage(storage),lang);
  }
  rememberLanguage('invalid',storage);assert.equal(initialLanguage(storage),'ru');
  assert.deepEqual([...store.entries()],[[languageKey,'ru']]);
  store.set(languageKey,'invalid');assert.equal(initialLanguage(storage),'en');
  const denied={getItem(){throw Error('denied')},setItem(){throw Error('denied')}};
  assert.equal(initialLanguage(denied),'en');assert.doesNotThrow(()=>rememberLanguage('ru',denied));
});
test('Russian numbers, dates and labels are localized without changing raw source values',()=>{
  assert.equal(numberLocale('ru'),'ru-RU');assert.equal(dateLocale('ru'),'ru-RU');
  assert.equal(new Intl.NumberFormat(numberLocale('ru')).format(1.25),'1,25');
  assert.equal(new Intl.DateTimeFormat(dateLocale('ru'),{day:'2-digit',month:'2-digit',year:'numeric',timeZone:'Asia/Riyadh'}).format(Date.UTC(2026,0,2)),'02.01.2026');
  const input='North Riyadh / شمال الرياض';
  assert.equal(displayZone(input,'ru'),'Север Эр-Рияда');
  assert.equal(displayZone(input,'en'),'North Riyadh');
  assert.equal(displayZone(input,'ar'),'شمال الرياض');
  assert.equal(displayLabel('Weekday model','ru'),'Будний день');
  assert.equal(displayLabel('User scenario','ru'),'User scenario');
  assert.equal(apiMessage('ru','capacity','English diagnostic','Ошибка').includes('лимит'),true);
  assert.equal(apiMessage('ru','unknown','untranslated diagnostic','Ошибка'),'Ошибка');
  assert.equal(apiMessage('en','capacity','English diagnostic','Error'),'English diagnostic');
});
