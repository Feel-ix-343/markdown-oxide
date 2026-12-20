---
aliases: [fibre product, pullbacks]
tags: [ct/limits]
---
# Pullback

A pullback of f from X to Z and g from Y to Z is a [[Limit]] of the cospan X -> Z <- Y: an object P with projections to X and Y that agree in Z, universal among such. ^pbdef

## Definition

P with p1, p2 such that f p1 = g p2, and for every Q with q1, q2 satisfying f q1 = g q2 there is a unique arrow Q -> P. ^pbuniv

## Examples

- In Set: the subset of X x Y where f(x) = g(y).
- Preimages and intersections of subsets are pullbacks.
- Pulling back along a map is a functor between [[Slice category|slice categories]].

## Related

- [[Limits/Pushout]] — the dual
- [[Limits/Equalizer]]
- [[Product]]
