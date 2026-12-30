---
aliases: [functors, covariant functor]
tags: [ct/basics]
---
# Functor

A functor is the right notion of a map between [[Category|categories]]. It sends objects to objects and arrows to arrows while keeping identities and composition intact. ^fdef

## Definition

Given categories C and D, a functor F from C to D assigns an object F(X) to each object X and an arrow F(f) from F(X) to F(Y) to each arrow f from X to Y, so that F(id) = id and F(g . f) = F(g) . F(f). ^flaws

## Examples

- The [[Forgetful functor]] from groups to sets throws away the multiplication.
- The [[Free functor]] goes the other way and is its left adjoint, see [[Adjoint functors#Examples]].
- Every [[Monoid]] homomorphism is a functor between one-object categories.
- [[Hom functor|Hom functors]] Hom(A, -) are the prototypical [[Representable functor|representables]].

## Covariant vs. contravariant

A contravariant functor from C to D is a covariant functor from the [[Opposite category]] of C. [[Presheaf|Presheaves]] are the main example.

## Composition

Functors compose, and with identity functors this gives the category Cat of [[Small and large categories|small categories]].[^cat]

[^cat]: Cat itself is large, so it is not one of its own objects. See [[Mac Lane I.7 Foundations]].

## Related

- [[Natural transformation]] — maps between functors
- [[Full and faithful functors]]
- [[Equivalence of categories]]
