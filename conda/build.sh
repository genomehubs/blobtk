#!/bin/bash -e

if [ "$(uname)" == "Darwin" ]; then
    export HOME="/Users/distiller"
    export HOME=`pwd`
fi


# copy rust binary
mkdir -p $PREFIX/bin
cp $RECIPE_DIR/dist/blobtk $PREFIX/bin/blobtk
chmod 755 $PREFIX/bin/blobtk


# install python library from the abi3 wheel (one wheel covers CPython 3.10+)
WHEEL=$RECIPE_DIR/dist/blobtk-*-cp3*-abi3-*.whl
$PYTHON -m pip install $WHEEL

