The test of `tally list` compares the whole output

Why: a change in the layout went by unnoticed
Check: change a space in show() or cmd_list(); test_add_and_list fails
