// Shared pieces of the Members and access page.
import {createTextRow} from '../../../components/config-rows/config-rows.js';

export const node=(tag,text='',cls='')=>{const el=document.createElement(tag);el.textContent=text;el.className=cls;return el;};

/** A whole-number limit that may be empty; `save` gets the number, or undefined when emptied. */
export function createLimitRow(list,{title,hint,value,placeholder,empty,label=title,disabled,save}) {
  const row=createTextRow(list,{title,hint,placeholder,disabled,maxLength:9,value:value==null?'':String(value),
    onSave:async text=>{
      const entered=text.trim(),number=Number(entered);
      if(entered&&!(Number.isInteger(number)&&number>=1))throw Error('Use a whole number of at least 1, or leave it empty for '+empty+'.');
      await save(entered?number:undefined);
    }});
  row.control.inputMode='numeric';row.control.setAttribute('aria-label',label);
  return row;
}
