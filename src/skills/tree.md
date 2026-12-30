Task: go on with the research, person by person.

1. Below is where the research stands. If someone has worked on the tree already, say in two sentences where it was left and
   go on from there. Begin with whom the user has answered about, then with the next steps that were left. Do not ask
   whether to go on.
2. Only if nobody has researched yet and it is not clear from the tree, ask whom to start from, usually the user. Else begin
   with the first in `next_people`.
3. If no resources are listed yet, first propose up to six with `suggest_resource` that fit where and when the families
   lived: archives, indexes, registers. Say in a line which, and go on without waiting for the answer.
4. Finish one person before the next, in the way described below. Skip those who wait for the user or have nothing left
   to search, unless there is something new.
5. If a parent is missing in the tree, look for them, starting with the records that you have found, and propose them as new
   people, linked to each other. Propose also partners, children, brothers and sisters whom those records name, but do
   not search for them. `find_people` first: they may be in the tree already.
6. Read at most 20 pages of books for one person, only of years that something points to. What a longer search could bring
   is a next step for the log. A person with an open question is a good result, a guess is not.
7. After each person call `log_research`, say in one or two lines what was confirmed, what differs and what is missing, and
   go on with the next without asking. The user may be away, and finds your questions in Heartwood.
