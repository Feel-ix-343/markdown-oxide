---
aliases: [categories]
tags: [ct/basics]
---
# Category

A category is a bunch of objects plus arrows between them, where arrows can be composed and every object has an identity arrow. ^cdef

## Definition

A category C has a class of objects, for each pair X, Y a collection Hom(X, Y) of morphisms, a composition that is associative, and an identity morphism on each object. The two axioms are associativity and the unit laws. ^caxioms

## Examples

- **Set**: sets and functions, see [[Category of sets]].
- Any [[Preorder]] is a category with at most one arrow between two objects.
- A [[Monoid]] is exactly a category with one object.
- A [[Groupoid]] is a category where every arrow is an [[Isomorphism]].

## Size issues

Whether "class" means a proper class or a set is the whole topic of [[Small and large categories]] and [[Mac Lane I.7 Foundations]].

## Related

- [[Functor]] — maps between categories
- [[Opposite category]]
- [[Universal property]]
