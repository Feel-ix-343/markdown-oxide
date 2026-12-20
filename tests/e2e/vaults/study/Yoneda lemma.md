---
aliases: [Yoneda]
tags: [ct/basics, exam-prep]
---
# Yoneda lemma

The Yoneda lemma says that natural transformations out of a representable functor Hom(A, -) into any functor F are the same thing as elements of F(A). ^yoneda

## Definition

For a locally small category C, an object A and a functor F from C to Set, the map sending a natural transformation to the image of id_A is a bijection, natural in A and F. ^ystatement

## Examples

- Taking F = Hom(B, -) gives that arrows B -> A correspond to natural transformations, so the [[Hom functor|Yoneda embedding]] is fully faithful.
- In a [[Preorder]] it says x <= y iff every upper set containing y contains x.

## Why does it matter?

Objects are determined by how other objects map into them. This is what makes [[Universal property|universal properties]] define things up to unique [[Isomorphism]], and it is the engine behind the [[Density theorem]].

## Proof sketch

Send a transformation to its value on id_A; conversely an element u of F(A) gives the transformation f |-> F(f)(u). The two constructions are inverse by naturality.[^proof]

[^proof]: The Wikipedia proof is a diagram chase on a single naturality square. I redid it on 2025-01-09.

## Related

- [[Representable functor]]
- [[Presheaf]]
- [[Natural transformation#Definition]]
