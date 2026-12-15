import test from 'node:test';
import assert from 'node:assert/strict';
const {costTotal,monthCost}=await import('./page.js');
test('cost this month sums priced rows and hides an unknown or zero total',()=>{
 assert.equal(costTotal([]),null);
 assert.equal(costTotal(undefined),null);
 assert.equal(costTotal([{calls:3,cost_micros:null}]),null);
 assert.equal(costTotal([{calls:3,cost_micros:0}]),null);
 assert.equal(costTotal([{cost_micros:1250000},{cost_micros:null},{cost_micros:2500}]),1252500);
});
test('cost this month is US dollars to the cent',()=>{
 assert.equal(monthCost(1252500),'$1.25');
 assert.equal(monthCost(12345678901),'$12,345.68');
 assert.equal(monthCost(5000),'$0.01');
 assert.equal(monthCost(4999),'Under $0.01');
});
