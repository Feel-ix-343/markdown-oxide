#!/usr/bin/env python3
"""Deterministic generator for the markdown-oxide end-to-end test vault.

Writes `tests/e2e/vaults/study/`:

* 100 topic notes: synthetic study notes on category theory topics (as if taken
  while reading the Wikipedia articles), written for this fixture. A handful of
  "anchor" notes (Category, Functor, Natural transformation, Yoneda lemma,
  Adjoint functors, Monad, Limits/Pullback) are written out in full, because the
  e2e tests make exact assertions against them. The rest are assembled from a
  per-topic table (definition, examples, related topics) and a fixed template.
* 100 daily notes, 2025-01-06 .. 2025-04-15 (`%Y-%m-%d`, the default
  `dailynote` format, in the vault root, the default `daily_notes_folder`).
* Extras: five maps of content in `MOCs/` (one indexes the daily notes, one
  embeds blocks with `![[...]]`), a 300-item reading list, a 12,000-line
  exercise log (links past line 10,000), and a note of fenced/inline code
  containing link- and tag-like text.

There is no randomness: every choice is a function of the note's index, so
re-running the script reproduces the committed vault byte for byte. The tests
read the committed files; run this script only to regenerate them, then re-run
`cargo test` (several expectations are counts over the whole vault).

Usage: python3 tests/e2e/generate_vault.py
"""

from __future__ import annotations

import datetime as dt
import hashlib
import shutil
from pathlib import Path

ROOT = Path(__file__).resolve().parent / "vaults" / "study"


def block_id(title: str) -> str:
    """Obsidian-style short block id, stable per title."""
    return hashlib.md5(title.encode()).hexdigest()[:6]


# ---------------------------------------------------------------------------
# Anchor notes: written out in full; the tests assert exact ranges in these.
# ---------------------------------------------------------------------------

ANCHORS: dict[str, str] = {}

ANCHORS["Category"] = """---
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
"""

ANCHORS["Functor"] = """---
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
"""

ANCHORS["Natural transformation"] = """---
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
"""

ANCHORS["Yoneda lemma"] = """---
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
"""

ANCHORS["Adjoint functors"] = """---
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
"""

ANCHORS["Monad"] = """---
aliases: [monads]
tags: [ct/monads]
---
# Monad

A monad on a category C is an endofunctor T with a unit from the identity to T and a multiplication from T T to T that satisfy associativity and unit laws. ^mdef

## Definition

A monad is a [[Monoid]] in the category of endofunctors, with composition as the tensor. Concretely: T, eta: Id => T and mu: TT => T with mu . T mu = mu . mu T and mu . T eta = mu . eta T = id. ^mlaws

## Examples

- The list monad on Set (free monoid).
- The powerset monad.
- Every adjunction F -| G gives the monad G F, see [[Adjoint functors#Properties]].

## In Haskell

```haskell
-- [[NotALink]] and #notatag are inside a code block
instance Monad [] where
  xs >>= f = concatMap f xs
```

## Related

- [[Kleisli category]]
- [[Eilenberg–Moore category]]
- [[Algebra over a monad]]
- [[Comonad]]
"""

ANCHORS["Limits/Pullback"] = """---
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
"""

# ---------------------------------------------------------------------------
# Template notes: (title, folder, aliases, tag, definition, examples, related)
# ---------------------------------------------------------------------------

T = []


def topic(title, folder="", aliases=(), tag="ct/basics", definition="", examples=(), related=()):
    T.append(dict(title=title, folder=folder, aliases=list(aliases), tag=tag,
                  definition=definition, examples=list(examples), related=list(related)))


topic("Limit", tag="ct/limits",
      definition="A limit of a diagram is a universal [[Cone]] over it: an object with arrows to every object of the diagram, compatible with the diagram's arrows, through which every other cone factors uniquely.",
      examples=["Products, equalizers and pullbacks are the basic shapes.", "The limit of the empty diagram is a terminal object."],
      related=["Colimit", "Diagram", "Complete category"])
topic("Colimit", tag="ct/limits",
      definition="The dual of a [[Limit]]: a universal cocone under a diagram. Colimits glue things together where limits carve things out.",
      examples=["Coproducts, coequalizers and pushouts.", "Quotients of sets by equivalence relations are coequalizers."],
      related=["Limit", "Filtered colimit", "Limits/Pushout"])
topic("Topos", aliases=["topoi", "toposes"], tag="ct/topos",
      definition="A topos is a category that behaves enough like **Set** to do mathematics inside it. The article distinguishes Grothendieck toposes (categories of sheaves on a [[Site]]) from [[Elementary topos|elementary toposes]].",
      examples=["**Set** itself.", "Presheaves on any small category."],
      related=["Sheaf", "Subobject classifier", "Internal logic"])
topic("Sheaf", aliases=["sheaves"], tag="ct/topos",
      definition="A sheaf on a space is a [[Presheaf]] whose sections can be glued uniquely whenever they agree on overlaps. Locality plus gluing.",
      examples=["Continuous real-valued functions on open sets.", "Locally constant functions."],
      related=["Stalk", "Sheafification", "Grothendieck topology"])
topic("Monoidal category", tag="ct/monoidal",
      definition="A category with a tensor product, a unit object and associator and unitor isomorphisms satisfying the pentagon and triangle axioms.",
      examples=["Vector spaces with the tensor product.", "Sets with cartesian product."],
      related=["Braided monoidal category", "Monoidal functor", "String diagram"])
topic("Kan extension", aliases=["Kan extensions"], tag="ct/adjunctions",
      definition="Given F from C to E and K from C to D, the left Kan extension of F along K is the best approximation of F by a functor from D, universal among functors with a transformation from F. Mac Lane: all concepts are Kan extensions.",
      examples=["Adjoints are Kan extensions of the identity.", "Limits are right Kan extensions along the functor to the terminal category."],
      related=["Pointwise Kan extension", "Adjoint functors", "Ends and coends"])
topic("Product", folder="Limits", tag="ct/limits",
      definition="The product of X and Y is an object with two projections that is universal: maps into it are pairs of maps.",
      examples=["Cartesian product of sets.", "Meet in a poset."],
      related=["Limits/Coproduct", "Limit", "Universal property"])
topic("Coproduct", folder="Limits", tag="ct/limits",
      definition="The dual of [[Limits/Product|product]]: an object with two injections such that maps out of it are pairs of maps.",
      examples=["Disjoint union of sets.", "Free product of groups."],
      related=["Limits/Product", "Colimit"])
topic("Equalizer", folder="Limits", tag="ct/limits",
      definition="The equalizer of two parallel arrows f, g from X to Y is the universal arrow e into X with f e = g e.",
      examples=["In Set: the subset where f and g agree.", "Kernels in abelian groups."],
      related=["Limits/Coequalizer", "Limits/Pullback", "Monomorphism"])
topic("Coequalizer", folder="Limits", tag="ct/limits",
      definition="The dual of an equalizer: the universal arrow out of Y that makes two parallel arrows into Y equal.",
      examples=["Quotient of a set by the equivalence relation generated by f(x) ~ g(x)."],
      related=["Limits/Equalizer", "Epimorphism", "Colimit"])
topic("Pushout", folder="Limits", tag="ct/limits",
      definition="The colimit of a span X <- Z -> Y; glues X and Y along Z.",
      examples=["Wedge of two pointed spaces.", "Amalgamated free products (van Kampen)."],
      related=["Limits/Pullback", "Colimit"])
topic("Initial and terminal objects", aliases=["terminal object", "initial object"],
      definition="An initial object has exactly one arrow to every object; a terminal object has exactly one arrow from every object. Both are unique up to unique isomorphism.",
      examples=["In Set: the empty set is initial, any singleton is terminal.", "In groups the trivial group is both (a zero object)."],
      related=["Universal property", "Limit"])
topic("Isomorphism",
      definition="An arrow with a two-sided inverse. Isomorphic objects are indistinguishable by anything categorical.",
      examples=["Bijections in Set.", "Homeomorphisms in Top."],
      related=["Natural isomorphism", "Groupoid", "Monomorphism"])
topic("Monomorphism", aliases=["mono"],
      definition="An arrow m that is left-cancellable: m f = m g implies f = g. The categorical version of injective.",
      examples=["Injective functions in Set.", "In rings, monos are injective but not every epi is surjective."],
      related=["Epimorphism", "Subobject classifier"])
topic("Epimorphism", aliases=["epi"],
      definition="An arrow that is right-cancellable. Not always surjective: the inclusion of the integers into the rationals is an epi of rings.",
      examples=["Surjections in Set.", "Dense maps in Hausdorff spaces."],
      related=["Monomorphism", "Limits/Coequalizer"])
topic("Opposite category", aliases=["dual category"],
      definition="C^op has the same objects as C and all arrows reversed. Every theorem has a free dual.",
      examples=["Presheaves are functors out of C^op.", "The opposite of a poset reverses the order."],
      related=["Duality", "Presheaf"])
topic("Functor category",
      definition="For categories C and D, the functor category has functors from C to D as objects and [[Natural transformation|natural transformations]] as arrows.",
      examples=["Presheaf categories.", "Arrow categories (functors from the walking arrow)."],
      related=["Natural transformation", "Presheaf", "Yoneda lemma"])
topic("Representable functor", aliases=["representable"],
      definition="A Set-valued functor naturally isomorphic to Hom(A, -) for some object A, called the representing object.",
      examples=["The forgetful functor from groups is represented by the integers.", "The power set functor (contravariant) is represented by a two-element set."],
      related=["Yoneda lemma", "Hom functor", "Universal property"])
topic("Universal property",
      definition="Defining an object by how it maps to or from everything else, rather than by what it is made of. Formally: an initial object in a comma category.",
      examples=["Products, free groups, tensor products.", "The integers are initial among rings."],
      related=["Initial and terminal objects", "Comma category", "Representable functor"])
topic("Hom functor", aliases=["Yoneda embedding"],
      definition="For a locally small category, Hom(A, -) sends X to the set of arrows A -> X. Fixing the other slot gives the contravariant version.",
      examples=["The Yoneda embedding sends A to Hom(-, A)."],
      related=["Representable functor", "Yoneda lemma", "Presheaf"])
topic("Presheaf", aliases=["presheaves"], tag="ct/topos",
      definition="A functor from C^op to Set. On a space: assign data to open sets with restriction maps.",
      examples=["Representable presheaves Hom(-, A).", "Simplicial sets are presheaves on the simplex category."],
      related=["Sheaf", "Yoneda lemma", "Functor category"])
topic("Subobject classifier", tag="ct/topos",
      definition="An object Omega with an arrow true from the terminal object such that every mono is a pullback of true along a unique characteristic arrow.",
      examples=["In Set, Omega is a two-element set.", "In sheaves on a space, Omega assigns to U the set of open subsets of U."],
      related=["Elementary topos", "Monomorphism", "Limits/Pullback"])
topic("Cartesian closed category", aliases=["CCC"], tag="ct/monoidal",
      definition="A category with finite products in which every functor - x A has a right adjoint, the [[Exponential object|exponential]].",
      examples=["Set, Cat, any topos.", "Models of the simply typed lambda calculus."],
      related=["Exponential object", "Curry–Howard–Lambek correspondence", "Closed monoidal category"])
topic("Exponential object",
      definition="B^A with an evaluation map B^A x A -> B, universal: arrows C x A -> B correspond to arrows C -> B^A (currying).",
      examples=["Function sets in Set."],
      related=["Cartesian closed category", "Adjoint functors"])
topic("Equivalence of categories", aliases=["equivalence"],
      definition="A functor F with a functor G back such that GF and FG are naturally isomorphic to identities. Weaker than isomorphism, and the right notion of sameness.",
      examples=["Finite-dimensional vector spaces are equivalent to the category of matrices.", "Gelfand duality."],
      related=["Full and faithful functors", "Natural isomorphism", "Riehl 1.3 Exercises"])
topic("Full and faithful functors", aliases=["fully faithful"],
      definition="A functor is faithful if it is injective on each hom-set, full if surjective, fully faithful if both.",
      examples=["The forgetful functor from groups to sets is faithful but not full."],
      related=["Equivalence of categories", "Forgetful functor"])
topic("Forgetful functor",
      definition="A functor that forgets structure, like the underlying set of a group. Usually faithful, often has a left adjoint.",
      examples=["Grp -> Set.", "Top -> Set."],
      related=["Free functor", "Adjoint functors", "Concrete category"])
topic("Free functor",
      definition="The left adjoint to a forgetful functor; builds the free structure on some generators.",
      examples=["Free group on a set.", "Free vector space with a given basis."],
      related=["Forgetful functor", "Adjoint functors"])
topic("Comma category",
      definition="Given F from A to C and G from B to C, objects are triples (a, b, F a -> G b). Generalises slice categories.",
      examples=["Slices and coslices.", "Arrow category."],
      related=["Slice category", "Universal property"])
topic("Slice category",
      definition="C/X has arrows into X as objects and commuting triangles as morphisms.",
      examples=["Set/I is the category of I-indexed families of sets."],
      related=["Comma category", "Limits/Pullback"])
topic("Groupoid",
      definition="A category in which every arrow is invertible.",
      examples=["Fundamental groupoid of a space.", "A group is a one-object groupoid."],
      related=["Isomorphism", "Category"])
topic("Monoid",
      definition="A set with an associative binary operation and a unit. Categorically: a one-object category, or a monoid object in a [[Monoidal category]].",
      examples=["Natural numbers under addition.", "Strings under concatenation."],
      related=["Monad", "Monoidal category"])
topic("Preorder", aliases=["poset as a category"],
      definition="A reflexive transitive relation; as a category, at most one arrow between any two objects.",
      examples=["Divisibility on the natural numbers.", "Open sets of a space under inclusion."],
      related=["Category", "Galois connection"])
topic("Abelian category", tag="ct/homological",
      definition="An additive category with kernels and cokernels in which every mono is a kernel and every epi is a cokernel. The setting for homological algebra.",
      examples=["Abelian groups, modules over a ring.", "Sheaves of abelian groups."],
      related=["Additive category", "Exact sequence", "Derived functor"])
topic("Additive category", tag="ct/homological",
      definition="A category enriched in abelian groups with a zero object and biproducts.",
      examples=["Free abelian groups."],
      related=["Abelian category", "Enriched category"])
topic("Exact sequence", tag="ct/homological",
      definition="A sequence of arrows where the image of each equals the kernel of the next.",
      examples=["Short exact sequences 0 -> A -> B -> C -> 0."],
      related=["Abelian category", "Derived functor", "Spectral sequence"])
topic("Derived functor", tag="ct/homological",
      definition="Measures how far an additive functor fails to be exact, computed with resolutions. Ext and Tor are the classic ones.",
      examples=["Sheaf cohomology is the right derived functor of global sections."],
      related=["Exact sequence", "Abelian category"])
topic("Enriched category",
      definition="A category whose hom-objects live in a monoidal category V instead of Set.",
      examples=["Additive categories are Ab-enriched.", "Metric spaces are Lawvere-enriched over [0, infinity]."],
      related=["Monoidal category", "Additive category", "Higher/2-category"])
topic("2-category", folder="Higher", tag="ct/higher",
      definition="A category with 2-morphisms between morphisms, composing strictly. Cat is the motivating example.",
      examples=["Cat with functors and natural transformations."],
      related=["Higher/Bicategory", "Natural transformation", "Higher/Higher category theory"])
topic("Bicategory", folder="Higher", tag="ct/higher",
      definition="Like a 2-category but composition of 1-morphisms is only associative up to coherent invertible 2-cells.",
      examples=["Rings, bimodules and bimodule maps.", "Spans in a category with pullbacks."],
      related=["Higher/2-category", "Monoidal category", "Coherence theorem"])
topic("Higher category theory", folder="Higher", tag="ct/higher",
      definition="Categories with morphisms between morphisms between morphisms... The article mostly talks about (infinity, 1)-categories modelled by quasicategories.",
      examples=["Fundamental infinity-groupoid of a space."],
      related=["Higher/Simplicial set", "Higher/2-category", "Homotopy type theory"])
topic("Simplicial set", folder="Higher", tag="ct/higher",
      definition="A presheaf on the simplex category: sets of n-simplices with face and degeneracy maps.",
      examples=["The nerve of a category.", "Singular simplicial set of a space."],
      related=["Higher/Nerve of a category", "Presheaf"])
topic("Nerve of a category", folder="Higher", tag="ct/higher",
      definition="The simplicial set whose n-simplices are composable strings of n arrows. Fully faithful from Cat to simplicial sets.",
      examples=["The nerve of a group is a model of its classifying space."],
      related=["Higher/Simplicial set", "Category"])
topic("Grothendieck topology", tag="ct/topos",
      definition="A choice of covering families for each object of a category, abstracting open covers, stable under pullback and composition.",
      examples=["Open covers on the poset of open sets.", "The etale topology on schemes."],
      related=["Site", "Sheaf", "Lawvere–Tierney topology"])
topic("Site", tag="ct/topos",
      definition="A category equipped with a [[Grothendieck topology]]. Sheaves on a site form a Grothendieck topos.",
      examples=["Open sets of a space."],
      related=["Grothendieck topology", "Topos"])
topic("Étale space", tag="ct/topos",
      definition="A space with a local homeomorphism to X; sheaves on X are equivalent to étale spaces over X. The non-ASCII title is deliberate.",
      examples=["The étale space of a sheaf is the disjoint union of its stalks."],
      related=["Sheaf", "Stalk"])
topic("Stalk", tag="ct/topos",
      definition="The stalk of a sheaf at a point is the colimit of its sections over neighbourhoods of the point: germs.",
      examples=["Germs of continuous functions."],
      related=["Sheaf", "Filtered colimit", "Étale space"])
topic("Sheafification", tag="ct/topos",
      definition="The left adjoint to the inclusion of sheaves into presheaves; makes a presheaf into the closest sheaf.",
      examples=["Sheafifying the constant presheaf gives locally constant functions."],
      related=["Sheaf", "Reflective subcategory"])
topic("Elementary topos", tag="ct/topos",
      definition="A category with finite limits, exponentials and a subobject classifier (Lawvere and Tierney). Captures the logic of toposes without a site.",
      examples=["Finite sets.", "Any Grothendieck topos."],
      related=["Topos", "Subobject classifier", "Cartesian closed category"])
topic("Geometric morphism", tag="ct/topos",
      definition="An adjunction between toposes whose left adjoint (inverse image) preserves finite limits. The right notion of map of toposes.",
      examples=["A continuous map induces one between sheaf toposes."],
      related=["Topos", "Adjoint functors"])
topic("Internal logic", tag="ct/topos",
      definition="Every topos supports an intuitionistic higher-order logic in which formulas are interpreted as subobjects.",
      examples=["In sheaves on a space, truth values are open sets."],
      related=["Topos", "Categorical logic", "Subobject classifier"])
topic("Lawvere–Tierney topology", tag="ct/topos",
      definition="An arrow j from Omega to Omega that is idempotent, preserves true and commutes with meets; the internal version of a Grothendieck topology.",
      examples=["Double negation topology."],
      related=["Grothendieck topology", "Elementary topos"])
topic("Algebra over a monad", aliases=["T-algebra"], tag="ct/monads",
      definition="An object A with an arrow T A -> A compatible with the unit and multiplication of the monad T.",
      examples=["Algebras for the list monad are monoids."],
      related=["Monad", "Eilenberg–Moore category"])
topic("Kleisli category", tag="ct/monads",
      definition="Objects of C, arrows X -> T Y; composition uses the multiplication; the free T-algebras in disguise. ^kleisli-comp",
      examples=["Kleisli arrows of the Maybe monad are partial functions."],
      related=["Monad", "Eilenberg–Moore category"])
topic("Eilenberg–Moore category", tag="ct/monads",
      definition="The category of all algebras over a monad. Terminal among adjunctions inducing the monad, the Kleisli category is initial.",
      examples=["Eilenberg–Moore of the powerset monad is complete join-semilattices."],
      related=["Kleisli category", "Algebra over a monad", "Monadicity theorem"])
topic("Comonad", tag="ct/monads",
      definition="The dual of a [[Monad]]: an endofunctor with counit and comultiplication.",
      examples=["The stream comonad.", "Every adjunction gives the comonad F G."],
      related=["Monad", "Adjoint functors"])
topic("Distributive law", tag="ct/monads",
      definition="A natural transformation S T => T S compatible with both monad structures, making the composite T S a monad.",
      examples=["Multiplication distributes over addition: the ring monad from the monoid and abelian group monads."],
      related=["Monad"])
topic("Braided monoidal category", tag="ct/monoidal",
      definition="A monoidal category with natural isomorphisms A (x) B -> B (x) A satisfying hexagon identities.",
      examples=["Representations of quantum groups."],
      related=["Monoidal category", "Symmetric monoidal category"])
topic("Symmetric monoidal category", tag="ct/monoidal",
      definition="A braided monoidal category where braiding twice is the identity.",
      examples=["Vector spaces with the usual swap."],
      related=["Braided monoidal category", "Closed monoidal category"])
topic("Closed monoidal category", tag="ct/monoidal",
      definition="A monoidal category where tensoring with A has a right adjoint, the internal hom.",
      examples=["Vector spaces with linear maps as internal hom."],
      related=["Cartesian closed category", "Monoidal category"])
topic("Monoidal functor", tag="ct/monoidal",
      definition="A functor between monoidal categories with comparison maps F A (x) F B -> F(A (x) B) satisfying coherence.",
      examples=["The forgetful functor from vector spaces to sets is lax monoidal."],
      related=["Monoidal category", "Functor"])
topic("String diagram", tag="ct/monoidal",
      definition="Graphical calculus for monoidal categories: morphisms are boxes, objects are wires, tensor is side by side.",
      examples=["Proving the snake equations for duals by pulling a wire straight."],
      related=["Monoidal category", "Triangle identities"])
topic("Coherence theorem", tag="ct/monoidal",
      definition="Mac Lane's coherence theorem: in a monoidal category every diagram built from associators and unitors commutes.",
      examples=["Every monoidal category is equivalent to a strict one."],
      related=["Monoidal category", "Higher/Bicategory"])
topic("Ends and coends", aliases=["end", "coend"], tag="ct/adjunctions",
      definition="An end is a universal wedge for a functor from C^op x C; it generalises the set of natural transformations.",
      examples=["Nat(F, G) is the end of Hom(F a, G a)."],
      related=["Kan extension", "Profunctor"])
topic("Profunctor", aliases=["distributor"], tag="ct/adjunctions",
      definition="A functor from D^op x C to Set; a categorified relation.",
      examples=["Every functor gives two profunctors via hom-sets."],
      related=["Ends and coends", "Kan extension"])
topic("Pointwise Kan extension", tag="ct/adjunctions",
      definition="A Kan extension computed by a (co)limit formula at each object; exists when the target has enough limits.",
      examples=["Left Kan extension along the Yoneda embedding gives the nerve-realisation adjunction."],
      related=["Kan extension", "Comma category"])
topic("Density theorem",
      definition="Every presheaf is canonically a colimit of representables; the Yoneda embedding is dense.",
      examples=["Every simplicial set is a colimit of simplices."],
      related=["Yoneda lemma", "Presheaf", "Colimit"])
topic("Grothendieck fibration", aliases=["fibration"],
      definition="A functor p from E to B in which arrows of B lift to cartesian arrows of E. Equivalent to pseudo-functors B^op -> Cat via the [[Grothendieck construction]].",
      examples=["The codomain functor on a category with pullbacks."],
      related=["Limits/Pullback", "Indexed category"])
topic("Duality",
      definition="Statements about C give dual statements about C^op. Halves the work.",
      examples=["Products and coproducts.", "Monos and epis."],
      related=["Opposite category"])
topic("Diagram", tag="ct/limits",
      definition="A diagram of shape J in C is a functor from J to C.",
      examples=["A span is a diagram of shape . <- . -> ."],
      related=["Limit", "Commutative diagram", "Cone"])
topic("Commutative diagram",
      definition="A diagram where all paths with the same endpoints compose to the same arrow.",
      examples=["Naturality squares."],
      related=["Diagram", "Natural transformation"])
topic("Cone", tag="ct/limits",
      definition="A cone over a diagram is an apex with arrows to every object of the diagram, commuting with the diagram arrows.",
      examples=["Limits are terminal cones."],
      related=["Limit", "Diagram"])
topic("Filtered colimit", tag="ct/limits",
      definition="A colimit over a filtered category; commutes with finite limits in Set.",
      examples=["Direct limits of groups.", "Stalks of sheaves."],
      related=["Colimit", "Stalk"])
topic("Complete category", tag="ct/limits",
      definition="A category that has all small limits.",
      examples=["Set, Grp, Top."],
      related=["Limit", "Adjoint functor theorem"])
topic("Adjoint functor theorem", tag="ct/adjunctions",
      definition="Freyd's theorem: a limit-preserving functor from a complete locally small category has a left adjoint if it satisfies the solution set condition.",
      examples=["Existence of free groups without constructing them."],
      related=["Adjoint functors", "Complete category"])
topic("Reflective subcategory", tag="ct/adjunctions",
      definition="A full subcategory whose inclusion has a left adjoint (the reflector).",
      examples=["Abelian groups in groups (abelianisation).", "Sheaves in presheaves."],
      related=["Adjoint functors", "Sheafification"])
topic("Unit and counit", tag="ct/adjunctions",
      definition="An adjunction F -| G has a unit Id => G F and a counit F G => Id; the hom-set bijection can be recovered from them.",
      examples=["For free and forgetful: inclusion of generators, and evaluation of a formal word."],
      related=["Adjoint functors", "Triangle identities"])
topic("Triangle identities", aliases=["zig-zag identities"], tag="ct/adjunctions",
      definition="G epsilon . eta G = id and epsilon F . F eta = id; the axioms that make unit and counit an adjunction.",
      examples=["Drawn as string diagrams they are the snake equations."],
      related=["Unit and counit", "String diagram"])
topic("Monadicity theorem", tag="ct/monads",
      definition="Beck's theorem: a right adjoint is monadic iff it reflects isomorphisms and creates coequalizers of split pairs.",
      examples=["Forgetful functors from varieties of algebras are monadic."],
      related=["Monad", "Eilenberg–Moore category"])
topic("Lawvere theory",
      definition="A category with finite products generated by one object; models are product-preserving functors to Set.",
      examples=["The theory of groups."],
      related=["Monad", "Operad"])
topic("Operad",
      definition="Operations with many inputs and one output, with composition. Algebras over operads generalise algebras over Lawvere theories without diagonals.",
      examples=["The associative operad.", "Little disks operads."],
      related=["Lawvere theory", "Monoidal category"])
topic("Categorical logic",
      definition="Interpreting logical systems in categories: types as objects, terms as arrows, propositions as subobjects.",
      examples=["Regular logic in regular categories."],
      related=["Internal logic", "Curry–Howard–Lambek correspondence"])
topic("Curry–Howard–Lambek correspondence", aliases=["Curry-Howard"],
      definition="Propositions, types and objects of a cartesian closed category line up, as do proofs, programs and arrows.",
      examples=["Implication is the exponential."],
      related=["Cartesian closed category", "Categorical logic", "Homotopy type theory"])
topic("Category of sets",
      definition="Set: sets as objects, functions as arrows. The archetypal topos.",
      examples=["Every locally small category has Hom-functors into Set."],
      related=["Category", "Topos"])
topic("Concrete category",
      definition="A category with a faithful functor to Set, so objects have underlying sets.",
      examples=["Groups, rings, topological spaces.", "The homotopy category of spaces is not concretizable."],
      related=["Forgetful functor", "Full and faithful functors"])
topic("Mac Lane I.7 Foundations", aliases=["CWM I.7"],
      definition="Reading notes for Mac Lane's section on foundations: one universe, small means set-sized, large otherwise. Dotted name on purpose.",
      examples=["Cat of small categories is large.", "Set is locally small."],
      related=["Small and large categories", "Category"])
topic("Riehl 1.3 Exercises", aliases=["Riehl exercises"], tag="exam-prep",
      definition="Exercises on essentially surjective, full and faithful functors and equivalences from Riehl, Category Theory in Context, section 1.3. Another dotted name.",
      examples=["Show that an equivalence is full, faithful and essentially surjective.", "Show the converse needs choice."],
      related=["Equivalence of categories", "Full and faithful functors"])
topic("Small and large categories",
      definition="A category is small if its objects and arrows form sets, locally small if each hom is a set.",
      examples=["Set is locally small but not small."],
      related=["Mac Lane I.7 Foundations", "Category"])
topic("Natural isomorphism",
      definition="A natural transformation whose components are all isomorphisms; the isomorphisms of the functor category.",
      examples=["The double dual on finite-dimensional spaces."],
      related=["Natural transformation", "Equivalence of categories"])
topic("Whiskering",
      definition="Composing a natural transformation with a functor on either side: alpha H and K alpha.",
      examples=["T eta and eta T in the monad laws."],
      related=["Horizontal composition", "Natural transformation"])
topic("Horizontal composition",
      definition="Given alpha from F to G and beta from H to K with matching categories, beta * alpha goes from H F to K G.",
      examples=["Built from whiskering in two equal ways."],
      related=["Vertical composition", "Interchange law", "Whiskering"])
topic("Vertical composition",
      definition="Composing alpha from F to G with beta from G to H componentwise.",
      examples=["Composition in the functor category."],
      related=["Horizontal composition", "Interchange law"])
topic("Interchange law",
      definition="(delta . gamma) * (beta . alpha) = (delta * beta) . (gamma * alpha): vertical and horizontal composition commute.",
      examples=["It is what makes Cat a 2-category."],
      related=["Horizontal composition", "Vertical composition", "Higher/2-category"])

INTROS = [
    "Notes from reading the Wikipedia article on {t}.",
    "Second pass on {t}; the first read did not stick.",
    "Short note on {t}, written after the exercises.",
    "{t}: summary in my own words, plus things I got confused about.",
    "Reading log for {t}. Cross-check against [[Category]] basics when lost.",
    "Quick notes on {t} before the study group.",
]

QUESTIONS = [
    "How does this interact with [[Limit|limits]]?",
    "Is there a nice [[String diagram]] picture of this?",
    "What is the dual statement?",
    "Where does this show up in [[Topos]] theory?",
    "Can I phrase this as a [[Kan extension]]?",
    "Find a counterexample in groups.",
]


def link_for(title: str) -> str:
    return f"[[{title}]]"


def md_link_for(title: str) -> str:
    leaf = title.split("/")[-1]
    if " " in title:
        return f"[{leaf}](<{title}.md>)"
    return f"[{leaf}]({title})"


def frontmatter(aliases, tags) -> str:
    lines = ["---"]
    if aliases:
        lines.append("aliases: [" + ", ".join(aliases) + "]")
    lines.append("tags: [" + ", ".join(tags) + "]")
    lines.append("---")
    return "\n".join(lines) + "\n"


def render_topic(i: int, t: dict) -> str:
    title = t["title"]
    out = [frontmatter(t["aliases"], [t["tag"]])]
    out.append(f"# {title}\n")
    out.append(INTROS[i % len(INTROS)].format(t=title) + "\n")
    if i % 9 == 4:
        out.append("> [!tip] Intuition\n> Draw the diagram first, then read the definition.\n")
    out.append("## Definition\n")
    if "^" in t["definition"]:
        out.append(f"{t['definition']}\n")  # carries its own (hyphenated) block id
    else:
        out.append(f"{t['definition']} ^{block_id(title)}\n")
    out.append("## Examples\n")
    out.append("\n".join(f"- {e}" for e in t["examples"]) + "\n")
    out.append("## Related\n")
    rel = []
    for k, r in enumerate(t["related"]):
        # Every fifth note writes its related list with markdown links.
        rel.append("- " + (md_link_for(r) if i % 5 == 2 else link_for(r)))
    out.append("\n".join(rel) + "\n")
    if i % 3 == 0:
        out.append("## Open questions\n")
        out.append(f"- [ ] {QUESTIONS[i % len(QUESTIONS)]} #question\n")
    if i % 7 == 1:
        out.append(f"Wikipedia's framing of {title} differs from Riehl's.[^src]\n")
        out.append("[^src]: Compared against Riehl, Category Theory in Context, while preparing for the exam.\n")
    if i % 11 == 6:
        out.append("```text\n[[Not a link]] #not-a-tag inside a code block\n```\n")
    return "\n".join(out)


# ---------------------------------------------------------------------------
# Daily notes
# ---------------------------------------------------------------------------

START = dt.date(2025, 1, 6)
N_DAYS = 100

STUDY_ORDER = [
    "Category", "Functor", "Natural transformation", "Yoneda lemma", "Adjoint functors",
] + [t["title"] if not t["folder"] else f"{t['folder']}/{t['title']}" for t in T] + [
    "Monad", "Limits/Pullback",
]

AGENDA_SLOTS = ["09:00", "10:30", "13:00", "15:30", "17:00"]


def day_name(d: dt.date) -> str:
    return d.strftime("%Y-%m-%d")


def render_daily(i: int, d: dt.date) -> str:
    topic_a = STUDY_ORDER[i % len(STUDY_ORDER)]
    topic_b = STUDY_ORDER[(i * 7 + 3) % len(STUDY_ORDER)]
    review = STUDY_ORDER[(i * 13 + 5) % len(STUDY_ORDER)]
    prev, nxt = d - dt.timedelta(days=1), d + dt.timedelta(days=1)
    week_ago = d - dt.timedelta(days=7)
    out = ["---\ntags: [daily]\n---\n"]
    out.append(f"# {d.strftime('%A')}, {d.day} {d.strftime('%B %Y')}\n")
    if i % 4 == 3:
        out.append(f"Previous: [yesterday]({day_name(prev)}) | Next: [tomorrow]({day_name(nxt)})\n")
    else:
        out.append(f"Previous: [[{day_name(prev)}]] | Next: [[{day_name(nxt)}]]\n")
    out.append("## Agenda\n")
    out.append("\n".join([
        f"- {AGENDA_SLOTS[0]} Read the article on [[{topic_a}]]",
        f"- {AGENDA_SLOTS[2]} Work through [[{topic_b}#Examples]]",
        f"- {AGENDA_SLOTS[4]} Flashcards #review",
    ]) + "\n")
    out.append("## Tasks\n")
    tasks = [
        f"- [x] Summarise [[{topic_a}#Definition]] in my own words",
        f"- [{'x' if i % 2 else ' '}] Review [[{review}]]",
    ]
    if i >= 7:
        tasks.append(f"- [ ] Revisit the open question from [[{day_name(week_ago)}]]")
    if i % 10 == 5:
        tasks.append("- [ ] Ask the study group about [[Homotopy type theory]] #question")
    if i % 6 == 2:
        tasks.append("- [ ] Exercises from [[Riehl 1.3 Exercises]] #exam-prep")
    out.append("\n".join(tasks) + "\n")
    out.append("## Log\n")
    log = [f"Spent most of the day on {topic_a.split('/')[-1]}."]
    if i % 5 == 0:
        log.append("Key fact to remember: [[Yoneda lemma#^ystatement]].")
    if i % 8 == 3:
        log.append("The functor laws again: [[Functor#^flaws]].")
    if i % 9 == 0 and i > 0:
        log.append(f"Compare with what I wrote on [[{day_name(d - dt.timedelta(days=9))}#Log]].")
    out.append(" ".join(log) + "\n")
    return "\n".join(out)



# ---------------------------------------------------------------------------
# Extra notes: maps of content, long lists, a very long file, code blocks.
# These sit beside the 100 topic notes and 100 daily notes.
# ---------------------------------------------------------------------------

MOCS = {
    "MOCs/Category theory MOC": ("Home page for the category theory notes.", [
        ("Foundations", ["Category", "Functor", "Natural transformation", "Yoneda lemma", "Opposite category", "Small and large categories"]),
        ("Universal constructions", ["Universal property", "Limit", "Colimit", "Limits/Pullback", "Limits/Product"]),
        ("Adjunctions and monads", ["Adjoint functors", "Monad", "Kan extension"]),
        ("Other maps", ["MOCs/Limits MOC", "MOCs/Topos theory MOC", "MOCs/Monads and adjunctions MOC", "MOCs/Study log MOC"]),
    ]),
    "MOCs/Limits MOC": ("Everything about limits and colimits.", [
        ("Shapes", ["Limits/Product", "Limits/Coproduct", "Limits/Equalizer", "Limits/Coequalizer", "Limits/Pullback", "Limits/Pushout"]),
        ("General theory", ["Limit", "Colimit", "Cone", "Diagram", "Complete category", "Filtered colimit"]),
    ]),
    "MOCs/Topos theory MOC": ("Sheaves and toposes.", [
        ("Sheaves", ["Presheaf", "Sheaf", "Stalk", "Sheafification", "Étale space"]),
        ("Toposes", ["Topos", "Elementary topos", "Subobject classifier", "Geometric morphism", "Internal logic", "Lawvere–Tierney topology"]),
        ("Sites", ["Site", "Grothendieck topology"]),
    ]),
    "MOCs/Monads and adjunctions MOC": ("Adjunctions, monads and their algebras.", [
        ("Adjunctions", ["Adjoint functors", "Unit and counit", "Triangle identities", "Adjoint functor theorem", "Reflective subcategory"]),
        ("Monads", ["Monad", "Comonad", "Kleisli category", "Eilenberg–Moore category", "Algebra over a monad", "Monadicity theorem", "Distributive law"]),
    ]),
}


def render_moc(name: str, blurb: str, sections) -> str:
    title = name.split("/")[-1]
    out = ["---\ntags: [moc]\n---\n", f"# {title}\n", blurb + "\n"]
    for heading, links in sections:
        out.append(f"## {heading}\n")
        out.append("\n".join(f"- [[{l}]]" for l in links) + "\n")
    if title == "Category theory MOC":
        out.append("## Key statements\n")
        out.append("![[Functor#^fdef]]\n\n![[Yoneda lemma#^ystatement]]\n")
    return "\n".join(out)


def render_study_log_moc() -> str:
    out = ["---\ntags: [moc]\n---\n", "# Study log MOC\n", "Index of the daily notes, one section per month.\n"]
    month = None
    for i in range(N_DAYS):
        d = START + dt.timedelta(days=i)
        if d.month != month:
            month = d.month
            out.append(f"\n## {d.strftime('%B %Y')}\n")
        out.append(f"- [[{day_name(d)}]] — {STUDY_ORDER[i % len(STUDY_ORDER)].split('/')[-1]}")
    return "\n".join(out) + "\n"


def render_reading_list() -> str:
    """A long checklist: 300 items, nested every few lines."""
    out = ["---\ntags: [reading-list]\n---\n", "# Reading list\n",
           "Everything I still want to read, in rough order. Long on purpose.\n", "## Queue\n"]
    items = []
    for k in range(300):
        t = STUDY_ORDER[k % len(STUDY_ORDER)]
        box = "x" if k % 3 == 0 else " "
        items.append(f"- [{box}] {k + 1:03d}. Re-read [[{t}]] and write one example")
        if k % 10 == 9:
            items.append(f"    - [ ] Follow-up: compare with [[{STUDY_ORDER[(k * 3) % len(STUDY_ORDER)]}#Related]]")
    out.append("\n".join(items) + "\n")
    return "\n".join(out)


LONG_LINES = 12_000


def render_exercise_log() -> str:
    """A super-long note (12,000+ lines). Links beyond line 10,000 sit past the
    indexing cap on main (see #480/#490)."""
    lines = ["---", "tags: [exercises]", "---", "", "# Exercise log", "",
             "Running log of every exercise attempt. Very long on purpose.", ""]
    n = 0
    while len(lines) < LONG_LINES:
        if n % 500 == 0:
            lines += [f"## Block {n // 500 + 1}", ""]
        t = STUDY_ORDER[n % len(STUDY_ORDER)]
        lines.append(f"- Exercise {n + 1}: diagram chase for {t.split('/')[-1]}, attempt {n % 4 + 1}")
        n += 1
    lines += ["", "## Late entries", "",
              "- Final check of [[Kan extension]] after the 10k line mark ^latecheck",
              "- Also revisit [[Riehl 1.3 Exercises]] #exam-prep", ""]
    return "\n".join(lines)


CODE_SNIPPETS = """---
tags: [code]
---

# Code snippets

Snippets from programming the constructions. Links and tags inside code must not count.

## Haskell

```haskell
-- [[Functor]] in a comment inside a fence is not a link
fmap :: (a -> b) -> f a -> f b
-- #functor-law is not a tag here
```

## Tilde fence

~~~python
# [[Monad]] inside a tilde fence
xs = [[1, 2], [3, 4]]  # nested list literal, looks like a wikilink
~~~

## Fence inside a list item

1. Write the instance.

   ```toml
   [[not_a_wikilink_in_indented_fence]]
   ```

2. Check the laws against [[Monad#Definition]].

## Inline code

Use `[[double brackets]]` for wikilinks and `#tag` for tags; inline code is literal. A real link to [[Functor]] follows.

## Long code block

```rust
""" + "\n".join(f"let step_{k} = compose(f_{k}, g_{k}); // [[Category]] #not-a-tag" for k in range(60)) + """
```

After the code: [[Natural transformation]].
"""

# ---------------------------------------------------------------------------


def main() -> None:
    if ROOT.exists():
        shutil.rmtree(ROOT)
    ROOT.mkdir(parents=True)

    titles = set(ANCHORS)
    for t in T:
        titles.add(f"{t['folder']}/{t['title']}" if t["folder"] else t["title"])
    assert len(titles) == 100, len(titles)

    for name, text in ANCHORS.items():
        p = ROOT / f"{name}.md"
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text)

    for i, t in enumerate(T):
        p = ROOT / t["folder"] / f"{t['title']}.md"
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(render_topic(i, t))

    for i in range(N_DAYS):
        d = START + dt.timedelta(days=i)
        (ROOT / f"{day_name(d)}.md").write_text(render_daily(i, d))

    (ROOT / "MOCs").mkdir()
    for name, (blurb, sections) in MOCS.items():
        (ROOT / f"{name}.md").write_text(render_moc(name, blurb, sections))
    (ROOT / "MOCs" / "Study log MOC.md").write_text(render_study_log_moc())
    (ROOT / "Reading list.md").write_text(render_reading_list())
    (ROOT / "Exercise log.md").write_text(render_exercise_log())
    (ROOT / "Code snippets.md").write_text(CODE_SNIPPETS)


if __name__ == "__main__":
    main()
