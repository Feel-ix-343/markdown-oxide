---
aliases: [natural map, nat trans]
tags: [ct/basics]
---
# Natural transformation

A natural transformation is a map between two parallel [[Functor|functors]] F, G from C to D: one arrow per object, compatible with every arrow of C. ^ntdef

## Definition

A natural transformation from F to G is a family of components, one arrow from F(X) to G(X) per object X, such that the naturality square commutes for every arrow f from X to Y. ^ntsquare

## Examples

- The determinant is natural from GL_n to the units of the ring.
- The double-dual embedding of a vector space is natural; the single dual is not.
- Components of the unit of an adjunction, see [[Unit and counit]].

## Composition

There are two ways to compose: [[Vertical composition]] (I keep calling it that; the article just says composition) and [[Horizontal composition]], related by the [[Interchange law]].

## Related

- [[Natural isomorphism]]
- [[Functor category]]
- [[Yoneda lemma]]
