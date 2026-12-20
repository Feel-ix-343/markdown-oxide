---
aliases: [adjunction, adjunctions]
tags: [ct/adjunctions]
---
# Adjoint functors

An adjunction between F from C to D and G from D to C is a natural bijection between Hom(F X, Y) and Hom(X, G Y). F is the left adjoint, G the right adjoint. ^adjdef

## Definition

Equivalently, an adjunction is a pair of [[Natural transformation|natural transformations]] (the [[Unit and counit]]) satisfying the [[Triangle identities]]. ^adjunit

## Examples

- Free group is left adjoint to the forgetful functor from groups to sets: [[Free functor]] and [[Forgetful functor]].
- Product with A is left adjoint to exponentiation by A in a [[Cartesian closed category]].
- Limits are right adjoints to diagonal functors, see [[Limit]] and [[Colimit]].

## Properties

Left adjoints preserve colimits and right adjoints preserve limits. The [[Adjoint functor theorem]] gives a converse under size conditions. Every adjunction gives a [[Monad]].

## Related

- [[Reflective subcategory]]
- [[Kan extension]]
- [[Equivalence of categories]]
